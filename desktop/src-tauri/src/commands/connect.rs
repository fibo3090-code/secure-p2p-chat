//! Session establishment: hosting, connecting to peers (direct or relay),
//! and TOFU fingerprint confirmation.
use crate::*;

/// Start hosting. `password` (optional) is the session-only connection
/// password peers must supply; never persisted.
#[tauri::command]
pub(crate) async fn start_host(
    port: u16,
    password: Option<String>,
    state: tauri::State<'_, Bridge>,
) -> Result<(), String> {
    ensure_ready(&state)?;
    // mDNS advertises reachability only, never identity (no fingerprint).
    let (pk, name) = {
        let id = lock_or_recover(&state.identity);
        (
            id.private_key().map_err(|e| e.to_string())?,
            id.name.clone(),
        )
    };
    let enable_mdns = {
        let mut mgr = state.manager.lock().await;
        mgr.set_host_password(password.filter(|p| !p.is_empty()));
        mgr.start_host(port, pk)
            .await
            .map(|_chat_id| ())
            .map_err(|e| e.to_string())?;
        // Listening is the user's standing choice, not a one-off: after a
        // restart nobody could reach them until they remembered to start it
        // again, and a peer's "Reconnect" just failed. The port they picked
        // is remembered with it, or a custom port chosen because 12345 was
        // taken fell back to 12345 at the next launch.
        mgr.config.auto_host_on_startup = true;
        if let Some(bound) = mgr.hosting_port.filter(|p| *p != 0) {
            mgr.config.listen_port = bound;
        }
        mgr.config.enable_mdns
    };
    persist_history(&state.manager, &state.history_path, &state.saved_sig).await;
    // Best-effort LAN advertisement.
    if enable_mdns {
        if let Some(d) = discovery(&state).as_mut() {
            if let Err(e) = d.register(&name, port) {
                tracing::warn!("mDNS registration failed: {e}");
            }
        }
    }
    Ok(())
}

/// The mDNS handle, created on first use.
fn discovery(state: &Bridge) -> MutexGuard<'_, Option<Discovery>> {
    let mut slot = lock_or_recover(&state.discovery);
    if slot.is_none() {
        *slot = Discovery::new().ok();
    }
    slot
}

/// Dial a peer directly. `password` (optional) is the host's session-only
/// connection password.
#[tauri::command]
pub(crate) async fn connect_peer(
    host: String,
    port: u16,
    password: Option<String>,
    state: tauri::State<'_, Bridge>,
) -> Result<(), String> {
    ensure_ready(&state)?;
    let pk = lock_or_recover(&state.identity)
        .private_key()
        .map_err(|e| e.to_string())?;
    let mut mgr = state.manager.lock().await;
    // Only the dial password: this must not clear the host's (TAURI-03).
    mgr.set_dial_password(password.filter(|p| !p.is_empty()));
    mgr.connect_to_host(&host, port, None, pk)
        .await
        .map(|_chat_id| ())
        .map_err(|e| e.to_string())
}

/// Peers discovered on the LAN via mDNS. Browsing runs only while the user has
/// opted in (`enable_mdns`), since it reveals presence; otherwise `enabled: false`.
#[tauri::command]
pub(crate) async fn list_discovered_peers(
    state: tauri::State<'_, Bridge>,
) -> Result<serde_json::Value, String> {
    ensure_ready(&state)?;
    let enabled = state.manager.lock().await.config.enable_mdns;
    if !enabled {
        return Ok(serde_json::json!({ "enabled": false, "peers": [] }));
    }
    if let Some(d) = discovery(&state).as_ref() {
        d.poll(&state.discovered);
    }
    let peers: Vec<serde_json::Value> = lock_or_recover(&state.discovered)
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "address": p.address,
                "port": p.port,
                "fingerprint": p.fingerprint,
            })
        })
        .collect();
    Ok(serde_json::json!({ "enabled": true, "peers": peers }))
}

/// Whether the conversation is locked (no new peer may connect; auto-rehost
/// paused), like the terminal client's `:lock`.
#[tauri::command]
pub(crate) async fn lock_state(state: tauri::State<'_, Bridge>) -> Result<bool, String> {
    ensure_ready(&state)?;
    Ok(state.manager.lock().await.is_conversation_locked())
}

/// Lock or unlock the conversation. Locking also stops the listener (existing
/// sessions keep running).
#[tauri::command]
pub(crate) async fn set_locked(
    locked: bool,
    state: tauri::State<'_, Bridge>,
) -> Result<(), String> {
    ensure_ready(&state)?;
    let resume = {
        let mut mgr = state.manager.lock().await;
        if locked {
            mgr.pause_listening();
            None
        } else {
            mgr.resume_listening_port()
        }
    };
    // Opening the door again resumes the listening that closing it stopped;
    // it used to say "accepting new peers" while nothing listened.
    if let Some(port) = resume {
        let pk = lock_or_recover(&state.identity)
            .private_key()
            .map_err(|e| e.to_string())?;
        // The listener closed by the lock is released by aborting its task,
        // which happens asynchronously: an unlock that follows quickly can
        // find the port still held for a moment. Retry briefly on that alone.
        let mut attempt = 0;
        let enable_mdns = loop {
            let mut mgr = state.manager.lock().await;
            match mgr.resume_listening(port, pk.clone()).await {
                Ok(_) => break mgr.config.enable_mdns,
                Err(e) if attempt < 20 && is_port_busy(&e.to_string()) => {
                    drop(mgr);
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(e) => {
                    // The door *is* open again — only the listener failed.
                    // Keep the port so the next toggle retries, and say what
                    // actually went wrong rather than "unlock failed".
                    mgr.resume_listening_failed(port);
                    return Err(format!(
                        "Accepting new peers, but could not listen on port {port}: {e}"
                    ));
                }
            }
        };
        if enable_mdns {
            let name = lock_or_recover(&state.identity).name.clone();
            if let Some(d) = discovery(&state).as_mut() {
                if let Err(e) = d.register(&name, port) {
                    tracing::warn!("mDNS registration failed: {e}");
                }
            }
        }
    }
    // A locked user must also stop advertising on the LAN.
    if locked {
        if let Some(d) = lock_or_recover(&state.discovery).as_mut() {
            if let Err(e) = d.unregister() {
                tracing::warn!("mDNS unregister on lock failed: {e}");
            }
        }
    }
    Ok(())
}

/// Stop listening for new peers. Conversations already running keep going.
///
/// Its own command because the old way — deleting the listener's placeholder
/// conversation — left the app "intending to host", and auto-rehost reopened
/// the port within a second.
#[tauri::command]
pub(crate) async fn stop_host(state: tauri::State<'_, Bridge>) -> Result<(), String> {
    ensure_ready(&state)?;
    {
        let mut mgr = state.manager.lock().await;
        // The direct listener only: a relay session opened beside it keeps
        // running (`stop_listener` for the direct one is `stop_hosting` minus
        // the relays). With no direct listener, stop whatever is left.
        let direct = mgr.direct_listener_id();
        match direct {
            Some(id) => mgr.stop_listener(id),
            None => mgr.stop_hosting(),
        }
        // Stopped on purpose: stay stopped across a restart too.
        mgr.config.auto_host_on_startup = false;
    }
    persist_history(&state.manager, &state.history_path, &state.saved_sig).await;
    if let Some(d) = lock_or_recover(&state.discovery).as_mut() {
        if let Err(e) = d.unregister() {
            tracing::warn!("mDNS unregister on stop failed: {e}");
        }
    }
    Ok(())
}

/// Hang up a conversation and keep it — history, name and trust. The peer
/// sees it go offline; either side can reconnect later.
#[tauri::command]
pub(crate) async fn disconnect(
    id: String,
    state: tauri::State<'_, Bridge>,
) -> Result<bool, String> {
    ensure_ready(&state)?;
    let uuid = parse_id(&id)?;
    Ok(state.manager.lock().await.disconnect_chat(uuid))
}

/// Refuse a caller at the safety-code prompt and block their key.
#[tauri::command]
pub(crate) async fn reject_and_block(
    id: String,
    state: tauri::State<'_, Bridge>,
) -> Result<(), String> {
    ensure_ready(&state)?;
    let uuid = parse_id(&id)?;
    state
        .manager
        .lock()
        .await
        .reject_and_block_fingerprint(uuid)
        .map_err(|e| e.to_string())?;
    *lock_or_recover(&state.pending_fp) = None;
    persist_history(&state.manager, &state.history_path, &state.saved_sig).await;
    Ok(())
}

/// The addresses a peer can use to reach this host: LAN (primary IPv4 + port)
/// and, when UPnP resolved one, external.
#[tauri::command]
pub(crate) async fn my_addresses(
    state: tauri::State<'_, Bridge>,
) -> Result<serde_json::Value, String> {
    ensure_ready(&state)?;
    let mgr = state.manager.lock().await;
    // The live listener's port, not the settings one.
    let port = mgr.hosting_port.unwrap_or(mgr.config.listen_port);
    let local = messenger_core::util::primary_local_ipv4()
        .map(|ip| messenger_core::util::format_host_port(&ip, port));
    Ok(serde_json::json!({
        "hosting": mgr.is_hosting,
        "local": local,
        "external": mgr.external_address,
    }))
}

/// Host through a blind relay. Returns the token the peer needs to dial in.
#[tauri::command]
pub(crate) async fn host_via_relay(
    relay: String,
    state: tauri::State<'_, Bridge>,
) -> Result<String, String> {
    ensure_ready(&state)?;
    let pk = lock_or_recover(&state.identity)
        .private_key()
        .map_err(|e| e.to_string())?;
    state
        .manager
        .lock()
        .await
        .start_host_via_relay(&relay, None, pk)
        .await
        .map(|(_chat_id, token)| token)
        .map_err(|e| e.to_string())
}

/// Dial a peer through a relay using the relay address + the token they shared.
#[tauri::command]
pub(crate) async fn connect_via_relay(
    relay: String,
    token: String,
    state: tauri::State<'_, Bridge>,
) -> Result<(), String> {
    ensure_ready(&state)?;
    let pk = lock_or_recover(&state.identity)
        .private_key()
        .map_err(|e| e.to_string())?;
    state
        .manager
        .lock()
        .await
        .connect_via_relay(&relay, &token, None, pk)
        .await
        .map(|_chat_id| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn confirm_fingerprint(
    id: String,
    accept: bool,
    state: tauri::State<'_, Bridge>,
) -> Result<(), String> {
    ensure_ready(&state)?;
    let uuid = parse_id(&id)?;
    let result = {
        let mut mgr = state.manager.lock().await;
        if accept {
            mgr.confirm_fingerprint(uuid, true)
        } else {
            // Ends the session; discards the chat only if this connection created it.
            mgr.reject_fingerprint(uuid)
        }
    }
    .map_err(|e| e.to_string());
    // Keep the prompt on failure so the user can retry.
    if result.is_ok() {
        *lock_or_recover(&state.pending_fp) = None;
        // The accepted fingerprint is on the chat now; save so trust survives a restart.
        persist_history(&state.manager, &state.history_path, &state.saved_sig).await;
    }
    result
}

/// The pending TOFU prompt, polled so a dropped `fingerprint-request` event
/// never leaves a session stuck unverified.
#[tauri::command]
pub(crate) fn pending_fingerprint(state: tauri::State<'_, Bridge>) -> Option<serde_json::Value> {
    if ensure_ready(&state).is_err() {
        return None;
    }
    lock_or_recover(&state.pending_fp)
        .as_ref()
        .map(fingerprint_prompt_json)
}

/// Whether a bind error means the port is still taken (Unix "in use", Windows
/// os error 10048).
fn is_port_busy(error: &str) -> bool {
    error.contains("in use") || error.contains("os error 10048")
}
