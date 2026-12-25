//! What a cut, a restart or a second connection must not do: lose a message,
//! show it twice, call it delivered when it is not, or split a conversation.

use super::test_support::*;
use super::*;
use std::time::Instant;
use tempfile::tempdir;

/// The history key, the same before and after a "restart".
static KEY: std::sync::LazyLock<[u8; 32]> = std::sync::LazyLock::new(rand::random);

fn peer_key() -> String {
    "ab".repeat(32)
}

/// A verified conversation with a live session, in a manager that saves.
fn saving_manager(dir: &Path) -> (ChatManager, Uuid, mpsc::UnboundedReceiver<ProtocolMessage>) {
    let mut mgr = manager_in(dir, false);
    std::fs::create_dir_all(&mgr.config.download_dir).unwrap();
    mgr.set_history_key(*KEY);
    let (chat, rx) = chat_with_session(&mut mgr, "Bob");
    mgr.chats.get_mut(&chat).unwrap().peer_fingerprint = Some(peer_key());
    mgr.ready_sessions.insert(chat);
    (mgr, chat, rx)
}

fn text(words: &str, timestamp: u64, seq: u64) -> ProtocolMessage {
    ProtocolMessage::Text {
        text: words.into(),
        timestamp,
        seq,
    }
}

fn acks(rx: &mut mpsc::UnboundedReceiver<ProtocolMessage>) -> Vec<u64> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|m| match m {
            ProtocolMessage::Ack { acked_seq, .. } => Some(acked_seq),
            _ => None,
        })
        .collect()
}

fn reload(dir: &Path, path: &Path) -> ChatManager {
    let mut mgr = manager_in(dir, false);
    mgr.set_history_key(*KEY);
    mgr.load_history_auto(path, &KEY).unwrap();
    // macOS temp folders are under /var, which loading refuses as a download
    // folder and replaces with the user's own.
    mgr.config.download_dir = dir.join("downloads");
    mgr
}

/// "Delivered" means it will still be there after a crash.
#[test]
fn a_receipt_waits_until_the_message_is_on_disk() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json.enc");
    let (mut mgr, chat, mut rx) = saving_manager(dir.path());
    let before = mgr.persisted_signature();
    frame(&mut mgr, chat, text("hello", 1_000, 1));
    mgr.poll_session_events();
    assert!(acks(&mut rx).is_empty(), "acknowledged before being saved");
    assert!(mgr.receipts_waiting_for_save());
    assert_ne!(before, mgr.persisted_signature(), "nothing asks for a save");

    // A snapshot covers only what it holds.
    let (snapshot, key) = mgr.history_snapshot().unwrap();
    frame(&mut mgr, chat, text("later", 2_000, 2));
    snapshot.save_encrypted(&path, &key).unwrap();
    mgr.poll_session_events();
    assert_eq!(acks(&mut rx), [1]);
    mgr.save_history(&path).unwrap();
    mgr.poll_session_events();
    assert_eq!(acks(&mut rx), [2]);
}

/// The receipts of the closing save leave before the goodbye.
#[test]
fn closing_acknowledges_what_the_last_save_covered() {
    let dir = tempdir().unwrap();
    let (mut mgr, chat, mut rx) = saving_manager(dir.path());
    frame(&mut mgr, chat, text("hello", 1_000, 1));
    mgr.save_history(&dir.path().join("history.json.enc"))
        .unwrap();
    mgr.say_goodbye_to_all();
    assert_eq!(acks(&mut rx), [1]);
}

/// The peer resends what it got no receipt for; we may well have it.
#[test]
fn a_resent_message_is_acknowledged_and_not_shown_twice() {
    let (mut mgr, chat) = manager_with_chat("Bob");
    let mut rx = wire_session_for_test(&mut mgr, chat);
    frame(&mut mgr, chat, text("ok", 1_000, 1));
    frame(&mut mgr, chat, text("ok", 1_000, 2));
    // Said again, a second later: that is another message.
    frame(&mut mgr, chat, text("ok", 2_000, 3));
    // A peer that stamps nothing cannot be matched on it.
    frame(&mut mgr, chat, text("ok", 0, 4));
    frame(&mut mgr, chat, text("ok", 0, 5));
    assert_eq!(mgr.chats[&chat].messages.len(), 4);
    assert_eq!(acks(&mut rx), [1, 2, 3, 4, 5]);
}

/// The stamp is what identifies a message, so it never repeats, and a resend
/// carries the original one.
#[test]
fn a_message_keeps_one_unique_stamp_across_a_resend() {
    let dir = tempdir().unwrap();
    let (mut mgr, chat, mut rx) = saving_manager(dir.path());
    let stamps = |rx: &mut mpsc::UnboundedReceiver<ProtocolMessage>| -> Vec<u64> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|m| match m {
                ProtocolMessage::Text { timestamp, .. } => Some(timestamp),
                _ => None,
            })
            .collect()
    };
    for _ in 0..20 {
        mgr.send_message(chat, "ok".into()).unwrap();
    }
    let first = stamps(&mut rx);
    let mut unique = first.clone();
    unique.dedup();
    assert_eq!(unique.len(), 20, "two messages share a stamp");

    mgr.handle_session_event(chat, SessionEvent::Disconnected);
    let mut rx = wire_session_for_test(&mut mgr, chat);
    mgr.handle_session_event(chat, SessionEvent::Ready);
    assert_eq!(stamps(&mut rx), first);
}

/// The app closed (or crashed) with a message in flight: it used to read
/// "sent" for ever, and was never sent again.
#[test]
fn a_message_in_flight_at_the_last_exit_is_sent_again() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json.enc");
    let (mut mgr, chat, _rx) = saving_manager(dir.path());
    // First message ever to this peer: no receipt has been seen yet.
    mgr.send_message(chat, "first contact".into()).unwrap();
    mgr.save_history(&path).unwrap();
    drop(mgr);

    let mut mgr = reload(dir.path(), &path);
    let message = &mgr.chats[&chat].messages[0];
    assert_eq!(message.queued_for, Some(peer_key()));
    let mut rx = wire_session_for_test(&mut mgr, chat);
    mgr.handle_session_event(chat, SessionEvent::Ready);
    assert!(std::iter::from_fn(|| rx.try_recv().ok())
        .any(|m| matches!(m, ProtocolMessage::Text { text, .. } if text == "first contact")));
}

/// History written before these fields existed must load, and its old
/// unconfirmed messages must not all be sent again.
#[test]
fn messages_from_an_older_version_are_left_alone() {
    let old = r#"{"id":"00000000-0000-0000-0000-000000000001","from_me":true,
        "content":{"type":"text","text":"old"},"timestamp":"2025-01-01T00:00:00Z"}"#;
    let old: Message = serde_json::from_str(old).unwrap();
    assert!(!old.awaiting_receipt && !old.failed && old.sent_at.is_none());
    let mut chat = Chat::new(Uuid::new_v4(), "Bob", ChatKind::Dm, Transport::Direct);
    chat.peer_fingerprint = Some(peer_key());
    let mut json = serde_json::to_value(&chat).unwrap();
    json.as_object_mut().unwrap().remove("peer_sends_receipts");
    let mut chat: Chat = serde_json::from_value(json).unwrap();
    assert!(!chat.peer_sends_receipts && chat.held_offers.is_empty());
    chat.messages.push(old);
    let mut mgr = ChatManager::default();
    let id = chat.id;
    mgr.chats.insert(id, chat);
    mgr.settle_messages_from_last_run();
    assert!(!mgr.chats[&id].messages[0].is_queued());
}

/// A complete file waiting for an answer was deleted at the next launch, with
/// neither side told.
#[test]
fn a_complete_offer_survives_a_restart() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json.enc");
    let (mut mgr, chat, _rx) = saving_manager(dir.path());
    frame(&mut mgr, chat, meta("notes.txt", 5, 1));
    frame(
        &mut mgr,
        chat,
        ProtocolMessage::FileChunk {
            chunk: b"hello".to_vec(),
            seq: 2,
        },
    );
    frame(&mut mgr, chat, ProtocolMessage::FileEnd { seq: 3 });
    mgr.save_history(&path).unwrap();
    drop(mgr);

    let mut mgr = reload(dir.path(), &path);
    assert_eq!(mgr.sweep_orphaned_spools(), 0, "the offer was swept away");
    let id = *mgr
        .active_transfers
        .iter()
        .find(|(_, t)| t.status == TransferStatus::AwaitingAcceptance)
        .expect("the offer is gone")
        .0;
    // The old wire number names some other frame on a new session.
    let mut rx = wire_session_for_test(&mut mgr, chat);
    mgr.accept_incoming_file(id).unwrap();
    assert!(acks(&mut rx).is_empty());
    assert_eq!(
        std::fs::read(mgr.config.download_dir.join("notes.txt")).unwrap(),
        b"hello"
    );
}

/// A tampered or moved spool is not adopted.
#[test]
fn an_offer_only_resumes_from_its_own_complete_spool() {
    let dir = tempdir().unwrap();
    let name = format!("tmp_{}_a.txt", Uuid::new_v4());
    let good = dir.path().join(&name);
    std::fs::write(&good, b"hello").unwrap();
    let other = dir.path().join("private.txt");
    std::fs::write(&other, b"hello").unwrap();
    let resume = |size, spool: &Path| IncomingFileSync::resume(dir.path(), "a.txt", size, spool);
    assert!(resume(5, &good).is_ok());
    assert!(resume(6, &good).is_err(), "incomplete");
    assert!(resume(5, &other).is_err(), "not one of our spools");
    let elsewhere = tempdir().unwrap();
    assert!(
        IncomingFileSync::resume(elsewhere.path(), "a.txt", 5, &good).is_err(),
        "outside the folder"
    );
}

/// Duplicate conversations left by older versions become one, with every
/// message, in order, and what was unread still unread.
#[test]
fn duplicate_conversations_are_folded_without_losing_anything() {
    let mut mgr = ChatManager::default();
    let at = |s: i64| chrono::DateTime::from_timestamp(1_700_000_000 + s, 0).unwrap();
    let mut add = |words: &[(&str, i64)], read: usize| {
        let mut chat = Chat::new(Uuid::new_v4(), "Bob", ChatKind::Dm, Transport::Direct);
        chat.peer_fingerprint = Some(peer_key());
        for (w, s) in words {
            let content = MessageContent::Text { text: (*w).into() };
            chat.messages.push(Message::received(content, at(*s)));
        }
        chat.read_count = read;
        let id = chat.id;
        mgr.chats.insert(id, chat);
        id
    };
    let big = add(&[("1", 1), ("2", 2), ("5", 5)], 3);
    let small = add(&[("3", 3), ("4", 4)], 1);
    let contact = Uuid::new_v4();
    mgr.contact_to_chat.insert(contact, small);
    // The contact's conversation is the one the user opens: it stays.
    mgr.merge_duplicate_conversations();
    assert!(!mgr.chats.contains_key(&big));
    let chat = &mgr.chats[&small];
    let words: Vec<_> = chat
        .messages
        .iter()
        .map(|m| match &m.content {
            MessageContent::Text { text } => text.as_str(),
            _ => "",
        })
        .collect();
    assert_eq!(words, ["1", "2", "3", "4", "5"]);
    assert_eq!(chat.read_count, 3, "\"4\" was not read yet");
    assert_eq!(mgr.contact_to_chat[&contact], small);
}

/// Both people click "connect" at once: two good sessions, and each side has
/// to drop the same one.
#[test]
fn crossed_dials_leave_both_sides_on_the_same_session() {
    let (low, high) = ("11".repeat(32), "ee".repeat(32));
    // (me, peer, arrival order) -> is the session kept the one I dialled?
    let kept_is_mine = |me: &str, peer: &str, mine_first: bool| {
        let mut mgr = ChatManager::default();
        mgr.set_my_fingerprint(me.to_string());
        let (dialled, _a) = chat_with_session(&mut mgr, "dialled");
        let (accepted, _b) = chat_with_session(&mut mgr, "accepted");
        mgr.meta_mut(dialled).outgoing = true;
        let order = if mine_first {
            [dialled, accepted]
        } else {
            [accepted, dialled]
        };
        assert!(mgr.keep_one_session(order[0], peer).is_some());
        let second = mgr.keep_one_session(order[1], peer);
        if second.is_none() {
            // What the callers do with a session that lost.
            mgr.teardown_session(order[1]);
        }
        assert_eq!(mgr.sessions.len(), 1);
        mgr.sessions.contains_key(&dialled)
    };
    for first in [true, false] {
        assert!(kept_is_mine(&low, &high, first));
        assert!(!kept_is_mine(&high, &low, first));
    }
}

/// The peer came back while its lost connection still looked alive here.
#[test]
fn a_returning_peer_replaces_its_old_session() {
    let mut mgr = ChatManager::default();
    let (old, _a) = chat_with_session(&mut mgr, "old");
    let (new, _b) = chat_with_session(&mut mgr, "new");
    mgr.keep_one_session(old, &peer_key()).unwrap();
    let freed = mgr.keep_one_session(new, &peer_key()).unwrap();
    assert_eq!(freed, [old]);
    assert!(mgr.sessions.contains_key(&new) && !mgr.sessions.contains_key(&old));
    assert!(
        mgr.toasts.is_empty(),
        "nothing was lost, nothing to announce"
    );
}

fn lost(mgr: &mut ChatManager, chat: Uuid) {
    mgr.handle_session_event(chat, SessionEvent::Disconnected);
}

/// A lost connection is dialled again; one that someone ended is not.
#[test]
fn only_a_lost_connection_is_dialled_again() {
    let dir = tempdir().unwrap();
    let start = || {
        let (mut mgr, chat, rx) = saving_manager(dir.path());
        mgr.chats.get_mut(&chat).unwrap().dial_address = Some("127.0.0.1:9".into());
        mgr.heard_from.insert(chat);
        (mgr, chat, rx)
    };
    let (mut mgr, chat, _rx) = start();
    lost(&mut mgr, chat);
    assert!(mgr.is_reconnecting(&chat));
    assert!(!mgr.reconnect_due(), "not in the same instant");

    // The user moves on: hanging up, blocking or deleting ends the attempts.
    mgr.delete_chat(chat);
    assert!(!mgr.is_reconnecting(&chat));

    let (mut mgr, chat, _rx) = start();
    mgr.handle_session_event(
        chat,
        SessionEvent::MessageReceived(ProtocolMessage::Bye { seq: 1 }),
    );
    lost(&mut mgr, chat);
    assert!(!mgr.is_reconnecting(&chat), "the peer hung up");

    let (mut mgr, chat, _rx) = start();
    mgr.disconnect_chat(chat);
    assert!(!mgr.is_reconnecting(&chat), "the user hung up");

    let (mut mgr, chat, _rx) = start();
    lost(&mut mgr, chat);
    assert!(
        mgr.disconnect_chat(chat),
        "giving up on it is a disconnect too"
    );
    assert!(!mgr.is_reconnecting(&chat));

    // They blocked us: our side was ready, theirs hung up without a word.
    let (mut mgr, chat, _rx) = start();
    mgr.heard_from.clear();
    mgr.meta_mut(chat).automatic = true;
    lost(&mut mgr, chat);
    assert!(!mgr.is_reconnecting(&chat), "ringing at a closed door");
    assert!(mgr.toasts.is_empty());

    // Never verified: a first contact is never dialled by the app itself.
    let (mut mgr, chat, _rx) = start();
    mgr.ready_sessions.clear();
    lost(&mut mgr, chat);
    assert!(!mgr.is_reconnecting(&chat));
}

/// Attempts get further apart, say nothing while they fail, and end.
#[test]
fn failed_attempts_back_off_quietly_and_stop() {
    let dir = tempdir().unwrap();
    let (mut mgr, chat, _rx) = saving_manager(dir.path());
    mgr.chats.get_mut(&chat).unwrap().dial_address = Some("127.0.0.1:9".into());
    mgr.heard_from.insert(chat);
    lost(&mut mgr, chat);
    mgr.toasts.clear();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let key = crate::core::generate_rsa_keypair(crate::RSA_KEY_BITS).unwrap();
    runtime.block_on(async {
        let started = Instant::now();
        while !mgr.reconnect_due() {
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(started.elapsed() < Duration::from_secs(10));
        }
        mgr.reconnect_lost(&key).await;
        assert!(!mgr.reconnect_due(), "one attempt at a time");
        while mgr.sessions.values().next().is_some() {
            mgr.poll_session_events();
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(started.elapsed() < Duration::from_secs(60));
        }
    });
    assert!(mgr.is_reconnecting(&chat), "one failure is not the end");
    assert!(!mgr.reconnect_due(), "no pause after a failure");
    let toasts: Vec<_> = mgr.toasts.iter().map(|t| &t.message).collect();
    assert!(toasts.is_empty(), "{toasts:?}");
    assert_eq!(mgr.chats.len(), 1, "an attempt left a conversation behind");
}

/// Waiting at a relay for a lost peer has no end of its own: it went on for as
/// long as the app ran, and showed a first-contact prompt for whoever had the
/// code.
#[tokio::test]
async fn waiting_at_a_relay_for_a_lost_peer_is_only_for_them_and_ends() {
    let dir = tempdir().unwrap();
    let (mut mgr, chat, _rx) = saving_manager(dir.path());
    let relay = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    mgr.meta_mut(chat).relay = Some(links::Rendezvous {
        server: relay.local_addr().unwrap().to_string(),
        token: generate_relay_token(),
        hosting: true,
    });
    mgr.heard_from.insert(chat);
    lost(&mut mgr, chat);
    let key = crate::core::generate_rsa_keypair(crate::RSA_KEY_BITS).unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !mgr.reconnect_due() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    mgr.reconnect_lost(&key).await;
    let session = mgr.host_placeholder_id().expect("waiting at the relay");
    let known = mgr.chats[&chat].peer_fingerprint.clone().unwrap();
    assert!(!mgr.is_uninvited(session, &known));

    mgr.toasts.clear();
    mgr.handle_session_event(
        session,
        SessionEvent::NewConnection {
            peer_addr: "relay:test".into(),
            fingerprint: "ee".repeat(32),
            sas: "123456".into(),
            chat_id: Uuid::new_v4(),
        },
    );
    assert!(
        mgr.pending_fingerprint().is_none(),
        "a stranger got a prompt"
    );
    assert!(mgr.toasts.is_empty());

    assert!(!mgr.reconnect_due());
    mgr.end_reconnect_window_for_test();
    assert!(mgr.reconnect_due());
    mgr.reconnect_lost(&key).await;
    assert!(!mgr.is_reconnecting(&chat));
    assert!(mgr.host_placeholder_id().is_none(), "still at the relay");
}

/// Blocking someone in the middle of a send left the file "sending" for ever,
/// and refused every later one.
#[test]
fn ending_a_session_fails_the_file_being_sent() {
    let dir = tempdir().unwrap();
    let (mut mgr, chat, _rx) = saving_manager(dir.path());
    let (transfer_id, message_id) = (Uuid::new_v4(), Uuid::new_v4());
    let c = mgr.chats.get_mut(&chat).unwrap();
    c.messages.push(Message {
        awaiting_receipt: true,
        ..Message::sent(
            message_id,
            MessageContent::File {
                filename: "a.bin".into(),
                size: 10,
                path: None,
            },
        )
    });
    mgr.active_transfers.insert(
        transfer_id,
        FileTransferState {
            id: transfer_id,
            chat_id: chat,
            filename: "a.bin".into(),
            size: 10,
            received: 3,
            status: TransferStatus::InProgress,
            seq: 0,
            direction: TransferDirection::Outgoing,
        },
    );
    mgr.pending_file_sends
        .entry(chat)
        .or_default()
        .push_back(PendingFileSend {
            chat_id: chat,
            message_id,
            filename: "a.bin".into(),
            transfer_id,
        });
    mgr.teardown_session(chat);
    assert!(mgr
        .active_transfers
        .get(&transfer_id)
        .is_none_or(|t| !matches!(t.status, TransferStatus::InProgress)));
    let message = &mgr.chats[&chat].messages[0];
    assert!(message.failed && !message.awaiting_receipt);
}
