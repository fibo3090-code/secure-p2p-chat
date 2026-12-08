//! Display names travel between peers (`ProtocolMessage::Profile`): once a
//! session is verified, each side announces its name and the other names the
//! conversation with it instead of an address or "Peer ab12…".
//!
//! Two real `ChatManager`s over a real socket, as the shipped app runs them.

use crate::common::*;

fn title(m: &p2pem_classic::app::ChatManager, chat: uuid::Uuid) -> String {
    m.get_chat(chat).expect("chat").title.clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_side_sees_the_name_the_other_chose_and_a_rename_follows() {
    let host_dir = tempfile::tempdir().expect("host dir");
    let client_dir = tempfile::tempdir().expect("client dir");
    let mut host = manager_in(host_dir.path());
    let mut client = manager_in(client_dir.path());
    host.set_my_display_name(Some("Alice"));
    client.set_my_display_name(Some("Bob"));

    let port = host_on_any_port(&mut host, rsa_key()).await;
    let (host_chat, client_chat) = dial_and_verify(&mut host, &mut client, port, rsa_key()).await;

    pump_pair(&mut host, &mut client, "names exchanged", |h, c| {
        title(h, host_chat) == "Bob" && title(c, client_chat) == "Alice"
    })
    .await;
    assert_eq!(
        host.get_chat(host_chat).unwrap().peer_name.as_deref(),
        Some("Bob")
    );

    // A rename reaches a peer already connected, without a reconnect.
    client.set_my_display_name(Some("Bobby"));
    pump_pair(&mut host, &mut client, "rename seen", |h, _| {
        title(h, host_chat) == "Bobby"
    })
    .await;

    // A name the user gave the conversation is theirs: the peer's next
    // announcement updates what it calls itself, never the title.
    host.rename_chat(host_chat, "Mon frère".to_string())
        .expect("rename");
    client.set_my_display_name(Some("Robert"));
    pump_pair(&mut host, &mut client, "second rename seen", |h, _| {
        h.get_chat(host_chat).unwrap().peer_name.as_deref() == Some("Robert")
    })
    .await;
    assert_eq!(title(&host, host_chat), "Mon frère");

    // And the conversation still carries messages after all that.
    client
        .send_message(client_chat, "salut".to_string())
        .expect("send");
    pump_pair(&mut host, &mut client, "message after names", |h, _| {
        texts(h, host_chat) == ["salut"]
    })
    .await;
}

/// A peer that announces nothing — an app from before names travelled, or one
/// whose user never chose a name — leaves the title as it was, and nothing
/// else changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_that_announces_nothing_keeps_its_old_label() {
    let host_dir = tempfile::tempdir().expect("host dir");
    let client_dir = tempfile::tempdir().expect("client dir");
    let mut host = manager_in(host_dir.path());
    let mut client = manager_in(client_dir.path());
    host.set_my_display_name(Some("Alice"));
    // The placeholder a fresh desktop identity carries is not announced.
    client.set_my_display_name(None);

    let port = host_on_any_port(&mut host, rsa_key()).await;
    let (host_chat, client_chat) = dial_and_verify(&mut host, &mut client, port, rsa_key()).await;
    let before = title(&host, host_chat);
    assert!(before.starts_with("Peer "), "{before}");

    // Wait for the client to have the host's name: the host announced on
    // Ready, so anything the client would have sent has been sent too.
    pump_pair(&mut host, &mut client, "host name arrives", |_, c| {
        title(c, client_chat) == "Alice"
    })
    .await;
    client
        .send_message(client_chat, "ping".to_string())
        .expect("send");
    pump_pair(&mut host, &mut client, "message arrives", |h, _| {
        texts(h, host_chat) == ["ping"]
    })
    .await;
    assert_eq!(title(&host, host_chat), before);
    assert_eq!(host.get_chat(host_chat).unwrap().peer_name, None);
}
