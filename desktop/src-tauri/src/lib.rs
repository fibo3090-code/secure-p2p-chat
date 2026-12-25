//! P2PEM desktop bridge (Phase 1).
//!
//! A thin Tauri layer over the existing, UI-agnostic `ChatManager` from the
//! client crate, driving it the same way the terminal client does — it owns an
//! `Identity` plus an `Arc<Mutex<ChatManager>>`, shares a single tokio runtime
//! with Tauri, and runs a background poll loop that drains `SessionEvent`s and
//! notifies the webview. The frontend (static `dist/`) talks to it over the commands below.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use messenger_core::identity::Identity;
use messenger_core::network::{DiscoveredPeer, Discovery};
use messenger_core::types::{
    Config, MessageContent, ToastLevel, TransferDirection, TransferStatus,
};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use tokio::sync::Mutex;
use uuid::Uuid;

use messenger_app::party_manager::{PartyDial, PartyJoinOutcome, PartyManager, PartyStatus};
use messenger_app::{ChatManager, FingerprintWarning, PendingFingerprint, SendOutcome};

/// The TOFU prompt currently published to the frontend, held for it to poll.
type PendingFp = Arc<StdMutex<Option<PendingFingerprint>>>;

/// Shared application state managed by Tauri.
struct Bridge {
    manager: Arc<Mutex<ChatManager>>,
    /// Client-side Party/Community server connections (channels, members, DMs).
    /// State is ephemeral and re-fetched on join — the server holds durable history.
    party: Arc<Mutex<PartyManager>>,
    /// Shared with the poll loop, which needs the private key for auto-rehost.
    identity: Arc<StdMutex<Identity>>,
    /// mDNS browse/advertise handle, created lazily when `enable_mdns` is on.
    discovery: Arc<StdMutex<Option<Discovery>>>,
    /// Peers found on the local network (mDNS), refreshed on demand.
    discovered: Arc<StdMutex<Vec<DiscoveredPeer>>>,
    history_path: PathBuf,
    /// Identity file (sibling of the history file).
    identity_path: PathBuf,
    /// Saved communities (`parties.json`, sibling of the history file): address,
    /// username, and the pinned server fingerprint, so joined communities survive
    /// a restart (one-click rejoin) and a changed server identity is detected.
    parties_path: PathBuf,
    /// The identity has no password yet (brand new, or a plaintext key from an
    /// older install), so a set-password step must come before anything else.
    needs_password_setup: AtomicBool,
    /// Pending TOFU fingerprint request, held as queryable state so a missed
    /// `fingerprint-request` event never strands a session awaiting verification.
    pending_fp: PendingFp,
    /// Set when startup found an identity file it could not read. The app boots
    /// into a dead state that only reports this, rather than generating a
    /// replacement identity and quietly abandoning the user's history.
    init_error: Option<String>,
    /// Shared with the poll loop so a command's save and the loop's save do not
    /// both write the same bytes. See [`SavedSig`].
    saved_sig: SavedSig,
    /// Exclusive lock on `<data_dir>/.lock`, held for the life of the process
    /// (TAURI-05). `None` only where no data dir could be resolved.
    _instance_lock: Option<std::fs::File>,
}

impl Bridge {
    fn needs_password_setup(&self) -> bool {
        self.needs_password_setup.load(Ordering::SeqCst)
    }

    fn password_setup_done(&self) {
        self.needs_password_setup.store(false, Ordering::SeqCst);
    }
}

/// Lock a std mutex, recovering from poisoning instead of panicking.
///
/// `Mutex::lock().unwrap()` turns one panic anywhere in the process into a
/// permanent, cascading failure: every later access panics too, and in the poll
/// loop that kills event processing entirely — the app looks frozen rather than
/// reporting anything. Every std mutex in the bridge guards a value that is
/// only ever read or wholly replaced, so a poisoned lock does not imply torn
/// state; carrying on is strictly better than dying.
fn lock_or_recover<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| {
        tracing::warn!("a bridge mutex was poisoned by an earlier panic; recovering");
        poisoned.into_inner()
    })
}

/// Parse an id the frontend sent, as a command error the UI can show.
fn parse_id(id: &str) -> Result<Uuid, String> {
    Uuid::parse_str(id).map_err(|e| e.to_string())
}

fn lock_identity(identity: &StdMutex<Identity>) -> MutexGuard<'_, Identity> {
    lock_or_recover(identity)
}

/// How the last history save went, shared between the poll loop, the commands
/// and the window-close handler.
#[derive(Default)]
struct SaveState {
    /// Signature of the state as of the last successful save. Both the poll
    /// loop and the commands write the *whole* encrypted history, so without a
    /// shared marker every user action cost two full rewrites: the command
    /// saved, then the next poll tick saw a signature it had not recorded and
    /// saved the identical bytes again. That write is O(total history) and
    /// fsynced.
    sig: Option<u64>,
    /// Why the last save failed; `None` once one succeeds. While it is set,
    /// everything since the last good save exists only in memory, so the UI
    /// must say so (`history_status`).
    error: Option<String>,
    /// The user tried to close the window while saving was failing and has been
    /// told what closing again will lose (see [`flush_before_close`]).
    close_warned: bool,
}

type SavedSig = Arc<StdMutex<SaveState>>;

/// Minimum gap between poll-loop history writes.
///
/// Each save re-encrypts and fsyncs the entire history, so one save per message
/// is O(total history) per message — quadratic over a conversation's life. This
/// bounds it to a couple of writes a second at worst while keeping the window of
/// not-yet-persisted messages short. It is a floor on the *poll loop* only:
/// commands that change something structural (rename, delete, settings, accepted
/// fingerprint) still save immediately, and the window-close handler flushes.
const HISTORY_SAVE_MIN_INTERVAL: Duration = Duration::from_secs(3);

/// Wait after `parties.json` could not be written.
const PARTIES_RETRY_INTERVAL: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

/// Best-effort encrypted history save. A no-op while the identity is still
/// locked (no history key) or when there is nothing to persist. Errors are not
/// returned — a transient disk failure must not break a live command — but they
/// are recorded in `saved_sig`, and the poll loop tells the UI: a failure that
/// was only logged let a user on a full disk go on talking with nothing said,
/// and lose all of it at the next restart.
///
/// Without this the desktop app never wrote history back: `unlock` loaded it,
/// but every message sent or received in a session was lost on restart.
///
/// On success the signature of exactly what was written is recorded in
/// `saved_sig`. It is captured under the same lock as the snapshot, so it
/// describes the bytes that actually went to disk even if state changes while
/// the encrypt+write runs off-thread. A failed save deliberately leaves the
/// signature alone, so the poll loop retries.
async fn persist_history(manager: &Arc<Mutex<ChatManager>>, path: &Path, saved_sig: &SavedSig) {
    // `history_snapshot()` fails only when the identity is still locked (no
    // history key); in that state there is nothing to persist. An unlocked but
    // empty history IS saved on purpose, so deleting the last chat sticks.
    let (snapshot, sig) = {
        let m = manager.lock().await;
        (m.history_snapshot(), state_signature(&m))
    };
    let Ok((history, key)) = snapshot else {
        // Nothing to save means nothing that failed to be saved.
        let mut saved = lock_or_recover(saved_sig);
        saved.error = None;
        saved.close_warned = false;
        return;
    };
    let path = path.to_path_buf();
    let error = match tokio::task::spawn_blocking(move || history.save_encrypted(&path, &key)).await
    {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(format!("{e:#}")),
        Err(e) => Some(format!("the save task stopped: {e}")),
    };
    let mut saved = lock_or_recover(saved_sig);
    match error {
        None => {
            *saved = SaveState {
                sig: Some(sig),
                ..SaveState::default()
            }
        }
        Some(e) => {
            tracing::warn!("desktop history save failed: {e}");
            saved.error = Some(e);
        }
    }
}

/// Save one last time as the window closes, and say whether it may close.
///
/// When that save fails, closing would destroy everything since the last good
/// one, so the first attempt is refused and the UI explains it (`history_status`
/// reports `close_warned`). A second attempt goes through: a user who cannot
/// free the disk must still be able to quit.
async fn flush_before_close(
    manager: &Arc<Mutex<ChatManager>>,
    path: &Path,
    saved_sig: &SavedSig,
) -> bool {
    persist_history(manager, path, saved_sig).await;
    let mut saved = lock_or_recover(saved_sig);
    if saved.error.is_none() || saved.close_warned {
        return true;
    }
    saved.close_warned = true;
    false
}

/// A cheap signature of the persisted-state surface (chat count + per-chat
/// message count, delivered count, and title length). Used by the poll loop to
/// save only when something actually changed, so received messages — and
/// delivery receipts, which flip `Message.delivered` without changing any
/// count — are persisted without rewriting the encrypted history on every
/// idle tick.
fn state_signature(mgr: &ChatManager) -> u64 {
    // One definition, shared with the terminal client's autosave.
    mgr.persisted_signature()
}

/// Reject any post-auth command while the identity is still locked or a password
/// setup is pending. The React shell already hides the UI in those states, but
/// the bridge must enforce the barrier itself so no command can mutate state or
/// start a session before unlock/set-password completes.
fn ensure_ready(state: &Bridge) -> Result<(), String> {
    // A broken identity blocks everything: any command that ran here would
    // operate on the throwaway identity created just to render the error.
    if let Some(err) = &state.init_error {
        return Err(err.clone());
    }
    if lock_identity(&state.identity).is_locked() {
        return Err("Unlock required".to_string());
    }
    if state.needs_password_setup() {
        return Err("Password setup required".to_string());
    }
    Ok(())
}

/// Run a native file dialog on a blocking thread, **owned by the app window**.
///
/// Without an explicit parent, rfd creates an unowned dialog. It is then free to
/// open *behind* the main window: the app stops responding to clicks (there is a
/// modal dialog, just not where the user can see it) with nothing on screen to
/// explain why. That reads as a freeze, and the usual reaction is to kill the
/// app — mid-transfer, mid-handshake.
///
/// The dialog is described as data ([`Dialog`]) rather than built by the
/// caller, so tests can answer it: under `cfg(test)` no window opens, the
/// request is recorded and a scripted answer returned (`tests::dialogs`).
/// That is what lets the commands behind a dialog — what a cancel does, what
/// a pick reaches, which name a save is pre-filled with — run in tests.
async fn native_file_dialog<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    dialog: Dialog,
) -> Result<Option<std::path::PathBuf>, String> {
    #[cfg(all(test, not(windows)))]
    {
        let _ = window;
        Ok(tests::dialogs::answer(dialog))
    }
    #[cfg(not(all(test, not(windows))))]
    {
        tokio::task::spawn_blocking(move || {
            let d = rfd::FileDialog::new().set_parent(&window);
            match dialog {
                Dialog::Open { title } => d.set_title(title).pick_file(),
                Dialog::Save { title, file_name } => {
                    d.set_title(title).set_file_name(file_name).save_file()
                }
                Dialog::Folder { title } => d.set_title(title).pick_folder(),
            }
        })
        .await
        .map_err(|e| e.to_string())
    }
}

/// A native file dialog to show: pick a file, save one under a suggested
/// name, or pick a folder. `None` from [`native_file_dialog`] means cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dialog {
    Open {
        title: &'static str,
    },
    Save {
        title: &'static str,
        file_name: String,
    },
    Folder {
        title: &'static str,
    },
}

mod commands;
use messenger_app::saved_parties::{
    load_saved_parties, open_party_password_versioned, seal_party_password,
    set_saved_party_password, upsert_saved_party, SavedParty,
};

// Not on Windows — see the dev-dependencies note in Cargo.toml.
#[cfg(all(test, not(windows)))]
mod tests;

/// The log filter when `RUST_LOG` is not set. Debug builds log at debug level
/// for development; a release build does not. Its debug output names files,
/// peer addresses and frame metadata, and on Linux stdout can end up in the
/// systemd journal, outside the app's encryption (audit PRIV-05).
pub(crate) fn default_log_filter(debug_build: bool) -> &'static str {
    if debug_build {
        "info,messenger_app=debug,messenger_core=debug"
    } else {
        "warn,p2pem_desktop=info"
    }
}

/// The full command registration, shared by the real app and the test harness
/// so a command can never be reachable in tests but unregistered in the app
/// (or vice versa).
fn invoke_handler<R: tauri::Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync {
    tauri::generate_handler![
        commands::auth::auth_status,
        commands::auth::unlock,
        commands::auth::set_password,
        commands::auth::change_password,
        commands::auth::set_display_name,
        commands::auth::export_identity,
        commands::auth::history_status,
        commands::auth::set_aside_history,
        commands::auth::export_diagnostics,
        commands::auth::open_data_dir,
        commands::auth::delete_all_data,
        commands::connect::lock_state,
        commands::connect::set_locked,
        commands::connect::stop_host,
        commands::connect::disconnect,
        commands::connect::reject_and_block,
        commands::chats::list_conversations,
        commands::chats::get_conversation,
        commands::chats::mark_read,
        commands::chats::set_presence,
        commands::chats::list_transfers,
        commands::chats::accept_transfer,
        commands::chats::decline_transfer,
        commands::chats::cancel_transfer,
        commands::auth::get_settings,
        commands::auth::update_settings,
        commands::auth::pick_download_dir,
        commands::chats::send_message,
        commands::chats::send_queued,
        commands::chats::discard_queued,
        commands::chats::send_file,
        commands::connect::start_host,
        commands::connect::connect_peer,
        commands::connect::host_via_relay,
        commands::connect::connect_via_relay,
        commands::connect::confirm_fingerprint,
        commands::chats::rename_chat,
        commands::chats::delete_chat,
        commands::chats::open_file,
        commands::chats::file_preview,
        commands::chats::open_url,
        commands::contacts::list_contacts,
        commands::contacts::remove_contact,
        commands::contacts::block_contact,
        commands::contacts::unblock_contact,
        commands::contacts::my_invite_link,
        commands::contacts::import_invite,
        commands::contacts::connect_contact,
        commands::contacts::redial,
        commands::contacts::save_contact,
        commands::contacts::block_chat,
        commands::connect::pending_fingerprint,
        commands::connect::list_discovered_peers,
        commands::connect::my_addresses,
        commands::party::party_join,
        commands::party::party_list,
        commands::party::party_history,
        commands::party::party_earlier,
        commands::party::party_post,
        commands::party::party_create_channel,
        commands::party::party_send_dm,
        commands::party::party_dm_history,
        commands::party::party_clear_error,
        commands::party::party_reconnect,
        commands::party::party_send_file,
        commands::party::party_send_file_dm,
        commands::party::party_download_file,
        commands::party::party_saved,
        commands::party::party_leave,
        commands::party::party_create_channel_kind,
        commands::party::party_delete_channel,
        commands::party::party_set_channel_access,
        commands::party::party_set_role,
        commands::party::party_remove_member,
        commands::party::party_unban,
        commands::party::party_refresh_banned,
        commands::party::party_delete_message,
        commands::party::party_refresh_files,
        commands::party::party_delete_file,
        commands::party::party_refresh_audit,
        commands::party::party_clear_notice,
        commands::party::party_share_file,
        commands::party::party_set_file_permissions,
    ]
}

/// The in-process log buffer: what the app has logged recently, for the
/// diagnostics bundle (QUAL-07).
fn app_logs() -> &'static messenger_app::logbuf::LogBuffer {
    static LOGS: std::sync::OnceLock<messenger_app::logbuf::LogBuffer> = std::sync::OnceLock::new();
    LOGS.get_or_init(messenger_app::logbuf::LogBuffer::new)
}

// ── Entry point ─────────────────────────────────────────────────────────────

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // ChatManager / core `tracing` logs go to stdout (captured by `tauri dev`)
    // *and* to an in-process buffer, which is what the diagnostics bundle
    // carries: a release build on Windows has no stdout at all, so without the
    // buffer every warning and error vanished (QUAL-07). Override with RUST_LOG.
    {
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;
        let _ = tracing_subscriber::registry()
            .with(
                tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                    tracing_subscriber::EnvFilter::new(default_log_filter(cfg!(debug_assertions)))
                }),
            )
            .with(tracing_subscriber::fmt::layer())
            .with(app_logs().clone())
            .try_init();
    }

    // One shared tokio runtime for both the ChatManager's spawned tasks and
    // Tauri's async commands. `tauri::async_runtime::set` makes Tauri schedule
    // async command handlers (and our poll loop) onto this runtime, so the
    // bare `tokio::spawn` calls inside ChatManager find a runtime context.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");
    tauri::async_runtime::set(rt.handle().clone());
    // Keep the runtime alive for the lifetime of the process.
    Box::leak(Box::new(rt));

    let bridge = init_bridge();
    // Crash reports go beside the app's own data, where the diagnostics
    // bundle and "open data folder" already point (QUAL-07).
    messenger_app::support::install_panic_hook_in(
        bridge.history_path.with_file_name("diagnostics"),
    );

    tauri::Builder::default()
        .manage(bridge)
        .invoke_handler(invoke_handler())
        .setup(|app| {
            open_main_window(app)?;
            let b = app.state::<Bridge>();
            spawn_poll_loop(app.handle().clone(), PollContext::from_bridge(&b));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Flush history synchronously on close so the final session state
            // (last messages, deletions) is never lost between poll-loop ticks.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let bridge = window.state::<Bridge>();
                let manager = bridge.manager.clone();
                let path = bridge.history_path.clone();
                let sig = bridge.saved_sig.clone();
                let may_close = tauri::async_runtime::block_on(async {
                    if !flush_before_close(&manager, &path, &sig).await {
                        return false;
                    }
                    // Each peer sees that we left, not a lost connection. The
                    // sessions write their `Bye` on the runtime's own threads;
                    // a moment is enough for one frame each.
                    let said = manager.lock().await.say_goodbye_to_all();
                    if said > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    }
                    true
                });
                if !may_close {
                    api.prevent_close();
                    let _ = window.emit("history-status", ());
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running P2PEM");
}

/// Open the window described in `tauri.conf.json` (`create: false` there, so
/// that it can be given its guards): it shows the app's own pages only. A link
/// a peer sent must open in the browser, never inside the app's frame, where a
/// remote page could pass for the app and ask for the password.
fn open_main_window(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let config = app
        .config()
        .app
        .windows
        .first()
        .ok_or("no window is configured")?;
    tauri::WebviewWindowBuilder::from_config(app.handle(), config)?
        .on_navigation(|url| {
            let own = is_app_page(url, cfg!(dev));
            if !own {
                tracing::warn!("blocked a navigation away from the app");
            }
            own
        })
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .build()?;
    Ok(())
}

/// Whether `url` is one of the app's own pages: the bundled ones (the origin
/// differs per platform) or, in development, the Vite server's.
fn is_app_page(url: &tauri::Url, dev: bool) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "http" | "https" if url.host_str() == Some("tauri.localhost") => url.port().is_none(),
        "http" => dev && url.host_str() == Some("127.0.0.1") && url.port() == Some(5173),
        _ => false,
    }
}

/// Build the identity + manager from the desktop app's data directory.
/// Take the exclusive advisory lock on `<data>/.lock` that marks the folder as
/// in use. The OS releases it when the process exits, however it exits, so a
/// crash never leaves the folder stuck.
fn acquire_instance_lock(data: &std::path::Path) -> Result<std::fs::File, String> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join(".lock"))
        .map_err(|e| format!("Could not open the data folder's lock file: {e}"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(format!(
            "P2PEM is already running with the data folder {}. Close the other \
             window first: two copies would each overwrite the other's message history.",
            data.display()
        )),
        Err(std::fs::TryLockError::Error(e)) => {
            // A filesystem without locking support should not make the app
            // unusable; it only loses this guard.
            tracing::warn!("could not lock the data folder ({e}); continuing without the single-instance guard");
            Ok(file)
        }
    }
}

fn init_bridge() -> Bridge {
    // The data dir holds `identity.json` (this peer's key/fingerprint) and the
    // encrypted history. It uses the desktop app's OWN identifier ("P2PEM"), NOT
    // the terminal client's ("EncryptedMessenger"): sharing one dir made both
    // apps load the same identity, so they were the same P2P peer and could not
    // connect to each other (a connection between them was a self-connection).
    // With distinct dirs the two apps are distinct peers and connect normally.
    //
    // `P2PEM_DATA_DIR` overrides it, so extra instances can each run with their
    // own identity/history — handy for testing several peers on one machine:
    //   P2PEM_DATA_DIR=%LOCALAPPDATA%\p2pem-test cargo tauri dev
    let data_dir: Option<PathBuf> = std::env::var_os("P2PEM_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            directories::ProjectDirs::from("com", "chat-p2p", "P2PEM")
                .map(|dirs| dirs.data_dir().to_path_buf())
        });

    // A failure to load an *existing* identity must never be papered over by
    // generating a new one: the history key is derived from the private key, so
    // a replacement identity silently makes every stored message unreadable and
    // changes the fingerprint every contact verified. When that happens the app
    // starts in an error state that the shell surfaces, and touches nothing.
    let mut init_error: Option<String> = None;
    let mut instance_lock: Option<std::fs::File> = None;
    let (history_path, identity, is_new) = if let Some(data) = data_dir {
        std::fs::create_dir_all(&data).ok();
        tracing::info!(data_dir = %data.display(), "using data directory");
        // One instance per data folder (TAURI-05). Two would each rewrite the
        // whole history from their own copy, and the last writer silently
        // destroys what only the other had received.
        let locked = match acquire_instance_lock(&data) {
            Ok(file) => {
                instance_lock = Some(file);
                Ok(())
            }
            Err(e) => Err(e),
        };
        match locked
            .and_then(|()| Identity::get_or_create(&data, "User").map_err(|e| e.to_string()))
        {
            Ok((id, isnew)) => (data.join("history.json.enc"), id, isnew),
            Err(e) => {
                tracing::error!("start-up refused: {e}");
                init_error = Some(e);
                // A throwaway in-memory identity so the app can boot far enough
                // to *show* the error. Every command is refused while
                // `init_error` is set, so it is never saved or used on the wire.
                (
                    data.join("history.json.enc"),
                    Identity::new_with_plaintext("User".to_string()).expect("identity"),
                    true,
                )
            }
        }
    } else {
        tracing::warn!("could not resolve a data directory; using a relative fallback");
        (
            PathBuf::from("history.json.enc"),
            Identity::new_with_plaintext("User".to_string()).expect("identity"),
            true,
        )
    };

    Bridge {
        _instance_lock: instance_lock,
        ..Bridge::new(identity, history_path, is_new, init_error)
    }
}

impl Bridge {
    /// The bridge over `identity`, with its files beside `history_path`. No
    /// instance lock: `init_bridge` adds the one it took, tests need none.
    fn new(
        identity: Identity,
        history_path: PathBuf,
        is_new: bool,
        init_error: Option<String>,
    ) -> Self {
        let mut chat_manager = ChatManager::new(Config::default());
        // Lets the manager refuse the user's own invite link.
        chat_manager.set_my_fingerprint(identity.fingerprint.clone());
        // Announced to each peer once it is verified, so they see a name.
        chat_manager.set_my_display_name(identity.announced_name());
        Bridge {
            manager: Arc::new(Mutex::new(chat_manager)),
            party: Arc::new(Mutex::new(PartyManager::new())),
            // A new identity, or a plaintext key in hand (no password), must
            // get a password before anything else.
            needs_password_setup: AtomicBool::new(is_new || !identity.is_locked()),
            identity: Arc::new(StdMutex::new(identity)),
            discovery: Arc::new(StdMutex::new(None)),
            discovered: Arc::new(StdMutex::new(Vec::new())),
            identity_path: history_path.with_file_name("identity.json"),
            parties_path: history_path.with_file_name("parties.json"),
            history_path,
            pending_fp: Arc::new(StdMutex::new(None)),
            init_error,
            saved_sig: SavedSig::default(),
            _instance_lock: None,
        }
    }
}

/// Signature of everything the chat UI renders (a superset of
/// `state_signature`): connection states, transfer progress, hosting and lock
/// state. The poll loop emits `state-updated` only when this changes, so an
/// idle app no longer makes the webview refetch conversations four times a
/// second.
///
/// Takes the already computed `state_signature`: the poll
/// loop needs both each tick, and computing the state signature walks every
/// message of every conversation — twice per tick was half the loop's cost
/// (PERF-09).
fn ui_signature_from(mgr: &ChatManager, state_sig: u64) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    state_sig.hash(&mut h);
    // TOFU trust (the "verified" badge) needs nothing here: accepting a
    // fingerprint changes `state_sig`, which hashes every chat's
    // `peer_fingerprint` — `the_ui_signature_moves_for_badges_and_hosting`
    // pins that it moves.
    for id in mgr.chat_ids() {
        mgr.is_connected(&id).hash(&mut h);
        mgr.is_ready(&id).hash(&mut h);
        mgr.is_reconnecting(&id).hash(&mut h);
    }
    // A dial that starts and fails between two polls leaves `is_connected`
    // false on both sides of it, but the webview fetched the conversation
    // while it was in flight and kept showing "Connected".
    mgr.session_epoch().hash(&mut h);
    // A transfer starting, finishing or failing changes what the chat pane
    // shows; its byte count ticking up does not need the whole conversation
    // refetched — that is `transfer_signature`'s job (PERF-01).
    for t in mgr.active_transfers_snapshot() {
        t.id.hash(&mut h);
        std::mem::discriminant(&t.status).hash(&mut h);
    }
    mgr.is_hosting.hash(&mut h);
    mgr.hosting_port.hash(&mut h);
    mgr.external_address.is_some().hash(&mut h);
    mgr.is_conversation_locked().hash(&mut h);
    mgr.contacts.len().hash(&mut h);
    h.finish()
}

/// Progress of the active transfers. While anything is in flight this moves
/// every tick; when it is the *only* thing that moved, the poll loop emits the
/// light `transfers-updated` (the frontend refetches the transfer list) instead
/// of `state-updated`, which refetched every conversation and re-serialized the
/// open one four times a second for the whole transfer (PERF-01).
fn transfer_signature(mgr: &ChatManager) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    for t in mgr.active_transfers_snapshot() {
        t.id.hash(&mut h);
        t.received.hash(&mut h);
    }
    h.finish()
}

/// Signature of the Communities surface, so `party-updated` fires only when
/// the directory or a thread actually changed.
fn party_signature(p: &PartyManager) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    for sid in p.server_ids() {
        sid.hash(&mut h);
        if let Some(conn) = p.server(sid) {
            conn.status.hash(&mut h);
            conn.server_name.hash(&mut h);
            // Hash what is actually *shown*, not how many rows there are. Hashing
            // the counts meant a member going online or offline — the count is
            // unchanged — produced an identical signature, so `party-updated`
            // never fired and the presence dots sat stale until something else
            // happened to change a count.
            for c in &conn.channels {
                c.id.hash(&mut h);
                c.name.hash(&mut h);
                c.kind.hash(&mut h);
                c.members.hash(&mut h);
            }
            for m in &conn.members {
                m.id.hash(&mut h);
                m.username.hash(&mut h);
                m.online.hash(&mut h);
                m.role.hash(&mut h);
            }
            conn.last_error.hash(&mut h);
            conn.last_notice.hash(&mut h);
            // The Drive listing, quota and audit log arrive asynchronously well
            // after the request that asked for them, so they have to be part of
            // the signature or the panel that asked would never be told.
            conn.files.len().hash(&mut h);
            for f in &conn.files {
                f.hash.hash(&mut h);
                f.location.hash(&mut h);
                f.name.hash(&mut h);
                f.perms.hash(&mut h);
            }
            conn.quota.map(|q| (q.used, q.server_used)).hash(&mut h);
            conn.audit.len().hash(&mut h);
            conn.banned
                .as_ref()
                .map(|b| b.iter().map(|m| m.id).collect::<Vec<_>>())
                .hash(&mut h);
            conn.deletions_seen.hash(&mut h);
            conn.audit.first().map(|a| a.at).hash(&mut h);
            // Per thread, the length *and* the last sequence: a retraction paired
            // with an arrival leaves the total unchanged but is a real change.
            let mut threads: Vec<_> = conn.messages.iter().collect();
            threads.sort_by_key(|(id, _)| **id);
            for (thread, msgs) in threads {
                thread.hash(&mut h);
                msgs.len().hash(&mut h);
                // Learning that there is nothing earlier changes no message.
                conn.earlier_messages(*thread).hash(&mut h);
                msgs.last().map(|e| (e.seq, e.timestamp)).hash(&mut h);
            }
        }
    }
    h.finish()
}

fn toast_level_str(l: ToastLevel) -> &'static str {
    match l {
        ToastLevel::Success => "success",
        ToastLevel::Error => "error",
        ToastLevel::Warning => "warning",
        ToastLevel::Info => "info",
    }
}

/// Everything the poll loop needs from the [`Bridge`], cloned once at startup so
/// the loop owns its handles rather than borrowing Tauri state on every tick.
struct PollContext {
    manager: Arc<Mutex<ChatManager>>,
    party: Arc<Mutex<PartyManager>>,
    identity: Arc<StdMutex<Identity>>,
    history_path: PathBuf,
    parties_path: PathBuf,
    pending_fp: PendingFp,
    saved_sig: SavedSig,
}

impl PollContext {
    fn from_bridge(b: &Bridge) -> Self {
        Self {
            manager: b.manager.clone(),
            party: b.party.clone(),
            identity: b.identity.clone(),
            history_path: b.history_path.clone(),
            parties_path: b.parties_path.clone(),
            pending_fp: b.pending_fp.clone(),
            saved_sig: b.saved_sig.clone(),
        }
    }
}

/// How often the auto-rehost check runs.
const REHOST_CHECK_INTERVAL: Duration = Duration::from_millis(1500);

/// What the poll loop remembers between ticks, so that it emits events and
/// writes files only when something actually changed.
#[derive(Default)]
struct PollMemory {
    last_ui_sig: Option<u64>,
    last_transfer_sig: Option<u64>,
    last_party_sig: Option<u64>,
    /// Session id of the TOFU prompt currently published to the frontend.
    last_fp_session: Option<Uuid>,
    /// Servers already recorded as Joined, so the saved-communities file is
    /// touched once per join (to fill in the server's display name), not every
    /// tick.
    joined_recorded: std::collections::HashSet<Uuid>,
    /// The password last sealed into `parties.json` for each server, so the
    /// file is rewritten only when it changes.
    passwords_recorded: std::collections::HashMap<Uuid, Option<String>>,
    /// The saved communities were rejoined after unlock (once per launch).
    saved_parties_joined: bool,
    /// Whether the webview was last told that the history is not being saved.
    save_failing: bool,
    /// `parties.json` could not be written and the user has been told; one
    /// toast per outage, not one per tick.
    parties_unsaved: bool,
    /// When to try `parties.json` again after a failure: on every tick, a
    /// damaged file was read and refused four times a second for ever.
    parties_retry: Option<std::time::Instant>,
}

impl PollMemory {
    /// Which refresh events one tick sends the webview, given this tick's
    /// signatures, and whether anything moved at all (which keeps the loop on
    /// its fast period).
    ///
    /// - `state-updated` when the rendered chat surface changed, or a TOFU
    ///   prompt was just published (its fallback polling must run): the
    ///   webview refetches everything, transfers included;
    /// - otherwise `transfers-updated` when only transfer progress moved — the
    ///   light refresh, instead of re-serialising every conversation four
    ///   times a second for the length of a transfer (PERF-01);
    /// - `party-updated` when the Communities surface changed.
    ///
    /// Nothing is sent for a tick on which nothing changed.
    fn refresh_events(
        &mut self,
        ui_sig: u64,
        transfer_sig: u64,
        party_sig: u64,
        new_prompt: bool,
    ) -> (Vec<&'static str>, bool) {
        let mut events = Vec::new();
        let transfers_moved = self.last_transfer_sig != Some(transfer_sig);
        self.last_transfer_sig = Some(transfer_sig);
        let mut moved = transfers_moved;
        if self.last_ui_sig != Some(ui_sig) || new_prompt {
            moved = true;
            self.last_ui_sig = Some(ui_sig);
            events.push("state-updated");
        } else if transfers_moved {
            events.push("transfers-updated");
        }
        if self.last_party_sig != Some(party_sig) {
            moved = true;
            self.last_party_sig = Some(party_sig);
            events.push("party-updated");
        }
        (events, moved)
    }
}

/// Poll period while the user is looking, or something has just moved.
const POLL_FAST: Duration = Duration::from_millis(250);
/// Poll period in the background once nothing has moved for
/// [`POLL_IDLE_AFTER`]. A message arriving then is seen — and notified — at
/// most this late, and the first one puts the loop back on [`POLL_FAST`].
const POLL_SLOW: Duration = Duration::from_secs(1);
const POLL_IDLE_AFTER: Duration = Duration::from_secs(10);

/// How long the poll loop sleeps next (PERF-09). Four wakeups a second, for
/// as long as the app is open, is what an idle messenger costs a laptop
/// battery: it keeps the CPU out of its deep idle states.
fn poll_delay(focused: bool, quiet_for: Duration) -> Duration {
    if focused || quiet_for < POLL_IDLE_AFTER {
        POLL_FAST
    } else {
        POLL_SLOW
    }
}

/// The poll loop's clocks and memory, carried from one tick to the next.
struct PollState {
    memory: PollMemory,
    last_activity: std::time::Instant,
    last_rehost: std::time::Instant,
    /// Floor between poll-driven history writes — see `save_history_if_changed`.
    last_save: std::time::Instant,
}

impl PollState {
    fn new() -> Self {
        let now = std::time::Instant::now();
        Self {
            memory: PollMemory::default(),
            last_activity: now,
            last_rehost: now,
            last_save: now - HISTORY_SAVE_MIN_INTERVAL,
        }
    }
}

/// Periodically drain network events and notify the webview to refresh.
fn spawn_poll_loop(app: tauri::AppHandle, ctx: PollContext) {
    tauri::async_runtime::spawn(async move {
        let mut state = PollState::new();
        let mut delay = POLL_FAST;
        loop {
            tokio::time::sleep(delay).await;
            delay = ctx.tick(&app, &mut state).await;
        }
    });
}

impl PollContext {
    /// One pass of the poll loop: drain the network and the Communities,
    /// persist what changed, tell the webview, and say how long to sleep
    /// before the next pass. Separate from the loop so a test can run the
    /// loop's real body on a mock runtime, one tick at a time.
    async fn tick<R: tauri::Runtime>(
        &self,
        app: &tauri::AppHandle<R>,
        state: &mut PollState,
    ) -> Duration {
        self.join_saved_parties(&mut state.memory).await;
        let party_sig = self.poll_parties(&mut state.memory).await;
        self.auto_reconnect_parties().await;
        self.reconnect_lost_chats().await;
        if state.last_rehost.elapsed() >= REHOST_CHECK_INTERVAL {
            state.last_rehost = std::time::Instant::now();
            self.auto_rehost().await;
        }
        let (prompt, toasts, sig, ui_sig, transfer_sig, focused) = {
            let mut m = self.manager.lock().await;
            m.poll_session_events();
            // Drain ChatManager's internal toasts (Connected, errors,
            // "connection refused", …) so the webview can surface them.
            let toasts: Vec<(&'static str, String)> = std::mem::take(&mut m.toasts)
                .into_iter()
                .map(|t| (toast_level_str(t.level), t.message))
                .collect();
            // Peek, never take: the manager keeps the prompt until the user
            // actually answers it. Taking it here meant `confirm_fingerprint`
            // could no longer find the fingerprint to persist, and a second
            // peer's prompt silently replaced the first one's.
            let prompt = m.pending_fingerprint().cloned();
            let sig = state_signature(&m);
            (
                prompt,
                toasts,
                sig,
                ui_signature_from(&m, sig),
                transfer_signature(&m),
                m.ui_presence().focused,
            )
        };
        // Anything that moved — or a prompt waiting on the user — keeps
        // the loop fast for a while.
        let mut moved = !toasts.is_empty() || prompt.is_some();
        if self.save_history_if_changed(sig, state.last_save).await {
            state.last_save = std::time::Instant::now();
        }
        // Checked every tick, not only after this loop's own save: a command's
        // save can be the one that failed.
        let save_failing = lock_or_recover(&self.saved_sig).error.is_some();
        if save_failing != state.memory.save_failing {
            state.memory.save_failing = save_failing;
            moved = true;
            let _ = app.emit("history-status", ());
        }
        for (level, message) in toasts {
            let _ = app.emit(
                "toast",
                serde_json::json!({ "level": level, "message": message }),
            );
        }
        let new_prompt =
            self.publish_fingerprint_prompt(app, prompt, &mut state.memory.last_fp_session);
        // Emit refresh events only for what changed (see `refresh_events`).
        let (events, changed) =
            state
                .memory
                .refresh_events(ui_sig, transfer_sig, party_sig, new_prompt);
        moved |= changed;
        for event in events {
            let _ = app.emit(event, ());
        }
        if moved {
            state.last_activity = std::time::Instant::now();
        }
        poll_delay(focused, state.last_activity.elapsed())
    }
}

impl PollContext {
    /// Drain Party/Community server events (joins, channel/member updates,
    /// incoming messages) so the Communities pane stays live, and record newly
    /// joined communities. Returns the Communities signature.
    ///
    /// A community is saved — and its fingerprint pinned — only once the server
    /// has actually accepted us. Pinning at connect time meant a typo'd address
    /// or a wrong password left a permanent entry behind for a community the
    /// user never joined.
    async fn poll_parties(&self, memory: &mut PollMemory) -> u64 {
        let key = self.manager.lock().await.history_key;
        let mut p = self.party.lock().await;
        // Why `parties.json` could not be written on this tick, if it could not.
        let mut unsaved: Option<String> = None;
        p.poll_events();
        let now = std::time::Instant::now();
        if memory.parties_retry.is_some_and(|at| now < at) {
            return party_signature(&p);
        }
        for sid in p.server_ids() {
            let Some(conn) = p.server(sid) else { continue };
            match &conn.status {
                PartyStatus::Joined => {
                    if !memory.joined_recorded.contains(&sid) {
                        let saved = upsert_saved_party(
                            &self.parties_path,
                            SavedParty {
                                address: conn.address.clone(),
                                username: conn.username.clone(),
                                name: conn.server_name.clone(),
                                fingerprint: conn.server_fingerprint.clone(),
                                password: None,
                            },
                        );
                        // Recorded only once it is on disk, so a failure is
                        // tried again (see `PARTIES_RETRY_INTERVAL`).
                        match saved {
                            Ok(()) => memory.joined_recorded.insert(sid),
                            Err(e) => {
                                unsaved = Some(e);
                                continue;
                            }
                        };
                    }
                    // Kept, sealed, so the next launch rejoins without asking
                    // (and dropped again when it stops being good, e.g. a spent
                    // owner claim token).
                    let Some(key) = key else { continue };
                    let wanted = conn.password_to_remember().map(str::to_string);
                    if memory.passwords_recorded.get(&sid) == Some(&wanted) {
                        continue;
                    }
                    let sealed = wanted.as_deref().and_then(|pw| {
                        seal_party_password(&key, &conn.address, &conn.server_fingerprint, pw)
                    });
                    match set_saved_party_password(&self.parties_path, &conn.address, sealed) {
                        Ok(()) => {
                            memory.passwords_recorded.insert(sid, wanted);
                        }
                        Err(e) => unsaved = Some(e),
                    }
                }
                // A refused password is not tried again at the next launch —
                // when it *is* the saved one. A password typed by hand and
                // refused (a typo) says nothing about the saved one, and
                // erasing it turned one typo into retyping at every launch.
                PartyStatus::Rejected(reason)
                    // Being removed, or a name now taken, says nothing about
                    // the password either.
                    if reason.contains("password")
                        && conn.joined_with_remembered_password()
                        && memory.passwords_recorded.get(&sid) != Some(&None) =>
                {
                    match set_saved_party_password(&self.parties_path, &conn.address, None) {
                        Ok(()) => {
                            memory.passwords_recorded.insert(sid, None);
                        }
                        Err(e) => unsaved = Some(e),
                    }
                }
                _ => {}
            }
        }
        let sig = party_signature(&p);
        drop(p);
        let failing = unsaved.is_some();
        if let Some(e) = unsaved.filter(|_| !memory.parties_unsaved) {
            tracing::error!("{e}");
            self.manager.lock().await.add_toast(ToastLevel::Error, e);
        }
        memory.parties_unsaved = failing;
        memory.parties_retry = failing.then(|| now + PARTIES_RETRY_INTERVAL);
        sig
    }

    /// Rejoin every saved community once the identity is unlocked, with its
    /// pinned fingerprint and its sealed password, so a restart asks for
    /// nothing. Runs once per launch. Each one is put in the community
    /// manager as a dropped connection due for a reconnect, so the ordinary
    /// reconnect path dials it (no lock held, with backoff) — and meanwhile
    /// it is on screen: the user can leave one that is unreachable, and a
    /// server that answers with another key shows its `SECURITY` error
    /// instead of the community silently never appearing.
    async fn join_saved_parties(&self, memory: &mut PollMemory) {
        if memory.saved_parties_joined || lock_identity(&self.identity).is_locked() {
            return;
        }
        let Some(key) = self.manager.lock().await.history_key else {
            return;
        };
        memory.saved_parties_joined = true;
        let saved = match load_saved_parties(&self.parties_path) {
            Ok(saved) => saved,
            Err(e) => {
                tracing::warn!("not rejoining saved communities: {e}");
                return;
            }
        };
        let mut p = self.party.lock().await;
        for entry in saved {
            // Never a first contact: without a pin there is nothing to verify
            // the server against, so that one waits for the user.
            if entry.fingerprint.is_empty() {
                continue;
            }
            // Joined by hand meanwhile.
            let open = p.server_ids().into_iter().any(|id| {
                p.server(id)
                    .is_some_and(|c| c.address.eq_ignore_ascii_case(&entry.address))
            });
            if open {
                continue;
            }
            let password = match open_party_password_versioned(&key, &entry) {
                // Sealed the 1.18.0 way, directly under the history key: seal
                // it again under the derived key, asking nothing of the user.
                Some((password, true)) => {
                    let resealed =
                        seal_party_password(&key, &entry.address, &entry.fingerprint, &password);
                    if resealed.is_some() {
                        // The old seal still opens, so a failure only means
                        // doing this again at the next launch.
                        if let Err(e) =
                            set_saved_party_password(&self.parties_path, &entry.address, resealed)
                        {
                            tracing::warn!("{e}");
                        }
                    }
                    Some(password)
                }
                Some((password, false)) => Some(password),
                None => None,
            };
            p.add_saved(
                &entry.address,
                &entry.username,
                &entry.name,
                &entry.fingerprint,
                password,
            );
        }
    }

    /// Rejoin communities whose connection dropped (a server restart, a network
    /// change), against the pinned fingerprint and with the password kept in
    /// memory. Each dial runs on its own task with no lock held, like
    /// `party_join` (TAURI-04).
    async fn auto_reconnect_parties(&self) {
        let plans = self
            .party
            .lock()
            .await
            .due_reconnects(std::time::Instant::now());
        if plans.is_empty() {
            return;
        }
        let pk = {
            let id = lock_identity(&self.identity);
            if id.is_locked() {
                None
            } else {
                id.private_key().ok()
            }
        };
        let Some(pk) = pk else {
            let mut p = self.party.lock().await;
            for plan in plans {
                p.reconnect_failed(plan.server_id, "identity locked");
            }
            return;
        };
        for plan in plans {
            let party = self.party.clone();
            let pk = pk.clone();
            tokio::spawn(async move {
                let dialled =
                    PartyManager::dial(&plan.address, &pk, Some(plan.fingerprint.as_str())).await;
                let mut p = party.lock().await;
                let result = match dialled {
                    Ok(PartyDial::Verified(verified)) => p.reattach(plan.server_id, *verified),
                    Ok(PartyDial::NeedsVerification { .. }) => {
                        Err(anyhow::anyhow!("server asked for verification"))
                    }
                    Err(e) => Err(e),
                };
                match result {
                    Ok(()) => tracing::info!(address = %plan.address, "community reconnected"),
                    Err(e) => {
                        tracing::debug!(address = %plan.address, error = %e, "community reconnect failed");
                        p.reconnect_failed(plan.server_id, &e.to_string());
                    }
                }
            });
        }
    }

    /// Dial again the conversations whose connection was lost (see
    /// `ChatManager::reconnect_lost`).
    async fn reconnect_lost_chats(&self) {
        let mut m = self.manager.lock().await;
        if !m.reconnect_due() {
            return;
        }
        let pk = {
            let id = lock_identity(&self.identity);
            if id.is_locked() {
                return;
            }
            id.private_key().ok()
        };
        if let Some(pk) = pk {
            m.reconnect_lost(&pk).await;
        }
    }

    /// Re-open the listener after an accepted peer consumed it.
    ///
    /// Without this the app silently stops accepting new peers after the first
    /// one. Not gated on `auto_host_on_startup`: that setting decides whether
    /// hosting begins at launch, not whether hosting the user explicitly
    /// started survives its first peer — gating on it meant a user who clicked
    /// "Start hosting" with the setting off accepted exactly one peer, ever.
    /// `check_rehost_needed()` already requires `is_hosting` and an unlocked
    /// conversation, so stopping/locking still stops. A no-op while the
    /// identity is locked (no private key, config not loaded yet).
    async fn auto_rehost(&self) {
        let pk = {
            let id = lock_identity(&self.identity);
            if id.is_locked() {
                return;
            }
            match id.private_key() {
                Ok(pk) => pk,
                Err(_) => return,
            }
        };
        let mut m = self.manager.lock().await;
        if !m.check_rehost_needed() {
            return;
        }
        // Rebind the port actually in use, not the settings default — the user
        // may have typed another one in the Host pane, and rehosting elsewhere
        // silently invalidates the address they shared.
        let port = m.hosting_port.unwrap_or(m.config.listen_port);
        match m.start_host(port, pk).await {
            Ok(_) => tracing::info!(port, "auto-rehosted after a consumed listener"),
            Err(e) => tracing::warn!("auto-rehost failed: {e}"),
        }
    }

    /// Persist when the conversation surface changed (e.g. a received
    /// message), at most once per `HISTORY_SAVE_MIN_INTERVAL`. Returns whether
    /// it wrote.
    ///
    /// The marker is shared with the commands, which also save immediately, so
    /// a user action does not cost a second identical rewrite on the next tick.
    /// Coalesced because every save re-encrypts and fsyncs the WHOLE history:
    /// saving once per message makes a long conversation cost O(n²) over its
    /// life. Nothing is risked beyond that window — the close handler flushes
    /// synchronously, and the marker means a deferred change is still pending,
    /// not lost.
    async fn save_history_if_changed(&self, sig: u64, last_save: std::time::Instant) -> bool {
        // While saves are failing, keep trying even if nothing changed since:
        // that is what clears the warning once the disk is usable again.
        let already_saved = {
            let saved = lock_or_recover(&self.saved_sig);
            saved.error.is_none() && saved.sig == Some(sig)
        };
        if already_saved || last_save.elapsed() < HISTORY_SAVE_MIN_INTERVAL {
            return false;
        }
        persist_history(&self.manager, &self.history_path, &self.saved_sig).await;
        true
    }

    /// Publish whichever TOFU prompt is at the head of the manager's queue.
    /// Returns `true` when a new prompt appeared.
    ///
    /// Because the loop peeks rather than takes, this runs every tick — so the
    /// event only fires when the *identity* of the prompt changes, or a closed
    /// dialog would spring back open four times a second. When the user
    /// answers one, the next peer's prompt becomes the head and is emitted in
    /// its turn instead of being lost.
    fn publish_fingerprint_prompt<R: tauri::Runtime>(
        &self,
        app: &tauri::AppHandle<R>,
        prompt: Option<PendingFingerprint>,
        last_session: &mut Option<Uuid>,
    ) -> bool {
        let head = prompt.as_ref().map(|p| p.session_id);
        if head == *last_session {
            return false;
        }
        *last_session = head;
        let Some(prompt) = prompt else {
            // The queue drained (answered, or the session died): clear the
            // queryable copy so the fallback poll stops resurfacing a prompt
            // nobody can answer any more.
            *lock_or_recover(&self.pending_fp) = None;
            return false;
        };
        tracing::info!(peer = %prompt.peer_name, session = %prompt.session_id, "TOFU fingerprint verification requested");
        // Store it as queryable state first, then emit the event.
        let payload = fingerprint_prompt_json(&prompt);
        *lock_or_recover(&self.pending_fp) = Some(prompt);
        let _ = app.emit("fingerprint-request", payload);
        true
    }
}

/// The shape the frontend expects for a TOFU prompt (event and poll alike).
///
/// `warning` is `null` for an ordinary first use, otherwise
/// `{ kind: "key_changed", previous, repoints }` (`repoints`: the contact an
/// accept moves to the new key, or null), `{ kind: "invite_mismatch",
/// contact, expected }` (CRYPTO-04), or `{ kind: "contact_address_mismatch",
/// contact, expected }` (listener side: a saved contact's address, another
/// key). `Verify` leads with it, so none of them reads as a first contact.
fn fingerprint_prompt_json(prompt: &PendingFingerprint) -> serde_json::Value {
    let warning = match &prompt.warning {
        None => serde_json::Value::Null,
        Some(FingerprintWarning::KeyChanged { previous, repoints }) => serde_json::json!({
            "kind": "key_changed",
            "previous": previous,
            // The contact an accept repoints to the new key, or null.
            "repoints": repoints,
        }),
        Some(FingerprintWarning::InviteMismatch {
            contact_name,
            expected,
            ..
        }) => serde_json::json!({
            "kind": "invite_mismatch",
            "contact": contact_name,
            "expected": expected,
        }),
        Some(FingerprintWarning::ContactAddressMismatch {
            contact_name,
            expected,
            ..
        }) => serde_json::json!({
            "kind": "contact_address_mismatch",
            "contact": contact_name,
            "expected": expected,
        }),
    };
    serde_json::json!({
        "fingerprint": prompt.fingerprint,
        "peer_name": prompt.peer_name,
        "sas": prompt.sas,
        "chat_id": prompt.session_id.to_string(),
        "warning": warning,
    })
}
