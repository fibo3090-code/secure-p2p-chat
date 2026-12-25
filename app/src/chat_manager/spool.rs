//! Where a received file's chunks go: straight to disk, on a task of the
//! session's own.
//!
//! Chunks used to wait in the session's event queue for the manager's next
//! poll, and that queue has no limit: whenever the disk or the poll was slower
//! than the network, the file piled up in memory (2 GB after a 4 s stall), and
//! every chunk was written with the manager locked. Now
//! [`forward_session_events`] takes the chunks out of the queue and writes
//! them, and the session reads no further than a few of them ahead
//! (`network::INBOUND_CHUNKS_IN_FLIGHT`), so a slow disk slows the sender.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::Result;
use tokio::sync::mpsc;

use crate::core::ProtocolMessage;
use crate::transfer::IncomingFileSync;
use crate::types::SessionEvent;

/// Why a spool stopped taking chunks. The manager acts on it at its next poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SpoolProblem {
    /// More arrived than an offer nobody accepted may put on disk.
    OverAllowance,
    WriteFailed(String),
}

/// One incoming file on disk, shared by the manager (which decides) and the
/// session's writer (which writes).
pub(super) struct Spool {
    /// `None` once the manager has taken the file to finalize or delete it;
    /// later chunks then go nowhere.
    file: Mutex<Option<IncomingFileSync>>,
    problem: Mutex<Option<SpoolProblem>>,
    received: AtomicU64,
    allowance: AtomicU64,
    path: PathBuf,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Spool {
    /// `allowance`: how much may be written before the spool stops itself.
    pub(super) fn new(file: IncomingFileSync, allowance: u64) -> Self {
        Self {
            path: file.spool_path().to_path_buf(),
            received: AtomicU64::new(file.bytes_received()),
            file: Mutex::new(Some(file)),
            problem: Mutex::new(None),
            allowance: AtomicU64::new(allowance),
        }
    }

    /// Write one chunk, unless the spool was taken or has stopped.
    pub(super) fn write(&self, chunk: &[u8]) {
        let mut file = locked(&self.file);
        let Some(open) = file.as_mut() else { return };
        if locked(&self.problem).is_some() {
            return;
        }
        if open.bytes_received() > self.allowance.load(Ordering::Relaxed) {
            *locked(&self.problem) = Some(SpoolProblem::OverAllowance);
            return;
        }
        match open.write_chunk(chunk) {
            Ok(()) => self
                .received
                .store(open.bytes_received(), Ordering::Relaxed),
            Err(e) => {
                tracing::error!("Failed to write chunk: {}", e);
                *locked(&self.problem) = Some(SpoolProblem::WriteFailed(e.to_string()));
            }
        }
    }

    /// Where the bytes are.
    pub(super) fn spool_path(&self) -> &Path {
        &self.path
    }

    pub(super) fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    pub(super) fn problem(&self) -> Option<SpoolProblem> {
        locked(&self.problem).clone()
    }

    pub(super) fn set_allowance(&self, bytes: u64) {
        self.allowance.store(bytes, Ordering::Relaxed);
    }

    /// Take the file out, waiting for a chunk being written.
    pub(super) fn take(&self) -> Option<IncomingFileSync> {
        locked(&self.file).take()
    }

    /// Take the file out and delete it.
    pub(super) fn discard(&self) -> Result<()> {
        self.take().map_or(Ok(()), IncomingFileSync::abort_cleanup)
    }
}

/// The manager's answer to one `FileMeta`: where its chunks go, or `None` when
/// the offer was refused.
pub(super) type SpoolAnswer = Option<Arc<Spool>>;

/// Carry a session's events to the manager, writing file chunks on the way.
///
/// Order is kept: an event is passed on only once every chunk before it is on
/// disk, so `FileEnd` still means the file is complete. After a `FileMeta` it
/// waits for the manager, exactly one answer per offer; chunks that follow
/// wait in the session meanwhile.
pub(super) async fn forward_session_events(
    mut from_session: mpsc::UnboundedReceiver<SessionEvent>,
    to_manager: mpsc::UnboundedSender<SessionEvent>,
    mut answers: mpsc::UnboundedReceiver<SpoolAnswer>,
) {
    let mut spool: SpoolAnswer = None;
    let mut events = Vec::new();
    let mut chunks = Vec::new();
    while from_session.recv_many(&mut events, 64).await > 0 {
        for event in events.drain(..) {
            if let SessionEvent::FileChunk { .. } = event {
                chunks.push(event);
                continue;
            }
            write_chunks(&spool, &mut chunks).await;
            let offer = matches!(
                event,
                SessionEvent::MessageReceived(ProtocolMessage::FileMeta { .. })
            );
            let over = matches!(
                event,
                SessionEvent::MessageReceived(
                    ProtocolMessage::FileEnd { .. } | ProtocolMessage::FileCancel { .. }
                )
            );
            if to_manager.send(event).is_err() {
                return;
            }
            if over {
                // Chunks after the end belong to no file. Written, they made a
                // complete offer overflow, which deleted it.
                spool = None;
            }
            if offer {
                spool = answers.recv().await.flatten();
            }
        }
        write_chunks(&spool, &mut chunks).await;
    }
}

/// Write a run of chunks off the async runtime. Dropping each event is what
/// lets the session read another one.
async fn write_chunks(spool: &SpoolAnswer, chunks: &mut Vec<SessionEvent>) {
    if chunks.is_empty() {
        return;
    }
    let run = std::mem::take(chunks);
    let Some(spool) = spool.clone() else { return };
    let written = tokio::task::spawn_blocking(move || {
        for event in run {
            if let SessionEvent::FileChunk { chunk, .. } = &event {
                spool.write(chunk);
            }
        }
    });
    if let Err(e) = written.await {
        tracing::error!("Writing a received file stopped: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A peer that went on sending after `FileEnd` overflowed the declared
    /// size, and the write error deleted an offer that was complete.
    #[tokio::test]
    async fn chunks_after_the_end_of_a_file_do_not_touch_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = IncomingFileSync::new(dir.path(), "a.bin", 4).unwrap();
        let spool = Arc::new(Spool::new(file, u64::MAX));
        let (events, from_session) = mpsc::unbounded_channel();
        let (to_manager, mut manager) = mpsc::unbounded_channel();
        let (answers, answered) = mpsc::unbounded_channel();
        answers.send(Some(spool.clone())).unwrap();
        let chunk = |seq| SessionEvent::FileChunk {
            chunk: b"data".to_vec(),
            seq,
            slot: Default::default(),
        };
        let message = SessionEvent::MessageReceived;
        for event in [
            message(ProtocolMessage::FileMeta {
                filename: "a.bin".into(),
                size: 4,
                seq: 1,
            }),
            chunk(2),
            message(ProtocolMessage::FileEnd { seq: 3 }),
            chunk(4),
            message(ProtocolMessage::Ping { seq: 5 }),
        ] {
            events.send(event).unwrap();
        }
        drop(events);
        forward_session_events(from_session, to_manager, answered).await;
        while manager.recv().await.is_some() {}
        assert_eq!(spool.problem(), None);
        assert_eq!(spool.received(), 4);
    }
}
