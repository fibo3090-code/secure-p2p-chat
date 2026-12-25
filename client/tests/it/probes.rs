//! A measurement, not an assertion: how does saving cost scale with history size?
//!
//! A save serialises the whole history to find which message blocks changed, and
//! writes only those. This prints what one new message costs at several sizes,
//! in time and in bytes written, so the decision about whether that matters is
//! made from data rather than from the shape of the code.
//!
//! Ignored by default — it is a probe, not a test. Run with:
//!
//!   cargo test --release -p p2pem-classic --test it probes:: \
//!       -- --ignored --nocapture
//!
//! **`--release`, not optionally.** The numbers are here so a product decision
//! can be made from them, and the two things dominating this loop —
//! `serde_json` and ChaCha20-Poly1305 — are among the most inlining-sensitive
//! code in the tree. A debug build overstates both by roughly an order of
//! magnitude and does not overstate them by the *same* factor at every size, so
//! a debug run does not even preserve the shape of the curve. Deciding "this is
//! fine up to N messages" from a debug measurement decides it about a program
//! nobody runs.

use messenger_core::types::{Chat, ChatKind, Config, Message, MessageContent, Transport};
use p2pem_classic::app::ChatManager;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use uuid::Uuid;

fn chat_with(messages: usize) -> Chat {
    let mut chat = Chat {
        peer_fingerprint: Some("FE".repeat(32)),
        messages: Vec::with_capacity(messages),
        ..Chat::new(Uuid::new_v4(), "Probe", ChatKind::Dm, Transport::Direct)
    };
    for i in 0..messages {
        chat.messages.push(Message {
            id: Uuid::new_v4(),
            from_me: i % 2 == 0,
            content: MessageContent::Text {
                // Roughly a realistic message length.
                text: format!("message {i}: {}", "lorem ipsum dolor sit amet ".repeat(4)),
            },
            timestamp: chrono::Utc::now(),
            delivered: false,
            queued_for: None,
            awaiting_receipt: false,
            failed: false,
            sent_at: None,
        });
    }
    chat
}

#[test]
#[ignore = "measurement probe, not an assertion"]
fn how_does_saving_scale_with_history_size() {
    let dir = tempfile::tempdir().expect("dir");

    println!();
    println!("  messages |  on disk   | rewritten |  one save");
    println!("  ---------+------------+-----------+----------");

    for n in [1_000usize, 10_000, 50_000, 200_000] {
        let index = dir.path().join(format!("history-{n}.enc"));
        let blocks = dir.path().join(format!("history-{n}.enc.d"));
        let files = || -> HashMap<PathBuf, u64> {
            std::fs::read_dir(&blocks)
                .map(|d| d.flatten().collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .map(|e| (e.path(), e.metadata().map_or(0, |m| m.len())))
                .collect()
        };
        let index_size = || std::fs::metadata(&index).map_or(0, |m| m.len());

        let mut mgr = ChatManager::new(Config::default());
        mgr.set_history_key([7u8; 32]);
        let chat = chat_with(n);
        let id = chat.id;
        mgr.chats.insert(id, chat);
        mgr.save_history(&index).expect("first save");

        let mut spent = Duration::ZERO;
        let mut rewritten = 0;
        const REPS: u32 = 5;
        for _ in 0..REPS {
            let before = files();
            let message = chat_with(1).messages.remove(0);
            mgr.chats.get_mut(&id).unwrap().messages.push(message);
            let start = Instant::now();
            mgr.save_history(&index).expect("save");
            spent += start.elapsed();
            rewritten += index_size();
            for (path, size) in files() {
                if !before.contains_key(&path) {
                    rewritten += size;
                }
            }
        }
        println!(
            "  {:>8} | {:>7} KB | {:>6} KB | {:>7.1?}",
            n,
            (index_size() + files().values().sum::<u64>()) / 1024,
            rewritten / u64::from(REPS) / 1024,
            spent / REPS,
        );
    }
    println!();
}
