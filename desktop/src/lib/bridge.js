// Thin typed wrappers over the Tauri command bridge + adapters that map the
// Rust `ChatManager` shapes (Chat/ConvSummary/Message) into the presentational
// `contact` shape the ported components expect.
//
// When NOT running inside Tauri (e.g. opened in a plain browser for UI work),
// `api`/`onBridge` fall back to an in-memory mock so the whole UI is navigable
// without the Rust backend. Append `?mock=unlock`, `?mock=set_password`, or
// `?mock=error` to the URL to preview the auth and startup-failure screens.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { folderOf } from "./parse.js";
import { t, locale } from "../i18n/index.js";
import { fmtBytes } from "./format.js";
import { translateKnown } from "./backendText.js";

// The gate is the Tauri host object, deliberately, and **not**
// `import.meta.env.DEV`.
//
// That means the mock is compiled into the production bundle too. It is dead
// weight in the shipped app — `__TAURI_INTERNALS__` is always present inside
// the webview, so `realApi` is always what the app gets — but two things depend
// on the mock surviving the build, and they are worth writing down rather than
// leaving as an accident of how the condition happens to be spelled:
//
//   - The `built` smoke project serves `dist/` through `vite preview`, in a
//     plain browser with no Tauri host. Without the mock in the bundle, the very
//     first `api.authStatus()` rejects, `App.jsx` shows its boot error, and the
//     smoke test would be asserting that the error screen renders.
//   - Anyone opening the built output to look at the UI gets a navigable app
//     rather than a dead page.
//
// If this ever needs to become `import.meta.env.DEV` — to keep the mock out of
// the shipped bundle — the built smoke project needs a real answer for the
// bridge first, or it silently starts testing the boot-error path.
const inTauri = typeof window !== "undefined" && !!window.__TAURI_INTERNALS__;

// ── Shared rules the mock mirrors from the Rust bridge ──────────────────────
//
// These exist so the dev mock enforces the *same* rules as production. A mock
// that is more permissive than the real bridge is worse than no mock: it makes
// the security-relevant paths invisible during browser-based UI work, so the
// only place they are ever exercised is a user's machine.

/// Schemes `open_url` will hand to the OS. Mirrors the check in
/// `commands/chats.rs::open_url`, which refuses everything else.
///
/// The list is what matters, not the shape of the check: `javascript:` and
/// `data:` URIs passed to `window.open` execute in the opener's origin, so a
/// message body is enough to run script against the app if this is skipped.
export function isOpenableUrl(url) {
  return /^https?:\/\//i.test(String(url ?? "").trim());
}

/// Extensions the OS would *run* rather than display, and received content
/// that opens without asking. Mirror `RISKY_EXTENSIONS` / `INERT_EXTENSIONS`
/// in `commands/chats.rs` exactly — `bridge.test.js` compares them — because
/// the mock's job is to make the confirmation dialogs reachable in a browser.
export const RISKY_EXTENSIONS = new Set([
  "exe", "com", "scr", "pif", "bat", "cmd", "msi", "msp", "msc", "cpl", "hta",
  "vbs", "vbe", "jse", "wsf", "wsh", "ps1", "psm1", "reg", "lnk", "url", "scf",
  "inf", "chm", "application", "gadget", "jar", "js", "py", "pl", "rb", "php",
  "sh", "bash", "zsh", "command", "desktop", "run", "appimage", "app", "pkg",
  "deb", "rpm", "appref-ms", "settingcontent-ms", "library-ms", "search-ms",
  "diagcab", "appinstaller", "msix", "msixbundle", "appx", "appxbundle", "xll",
  "wsc", "sct", "vb", "ws", "ps1xml", "psc1", "jnlp", "website", "mde", "cab",
  "iso", "img", "vhd", "vhdx", "dmg", "docm", "dotm", "xlsm", "xltm", "xlam",
  "pptm", "potm", "ppam", "sldm", "html", "htm", "xhtml", "xht", "shtml", "mht",
  "mhtml", "svg", "svgz",
  "terminal", "tool", "scpt", "applescript", "workflow", "webloc", "inetloc",
  "fileloc", "mpkg",
]);

export const INERT_EXTENSIONS = new Set([
  "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif",
  "avif", "pdf", "txt", "md", "log", "mp3", "wav", "ogg", "oga", "flac",
  "m4a", "aac", "opus", "mp4", "m4v", "mov", "mkv", "webm", "avi",
]);

const lastExtension = (filename) => {
  const name = String(filename ?? "");
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
};

/// The extension that makes `filename` an executable, or null for ordinary
/// content. Only the *final* extension counts, so `holiday.jpg.exe` is caught.
export function executionRisk(filename) {
  const ext = lastExtension(filename);
  return ext && RISKY_EXTENSIONS.has(ext) ? ext : null;
}

/// Whether opening a received `filename` needs the user's say-so, as the
/// bridge decides it: null for known-inert content, otherwise the extension
/// (empty when there is none) and whether the OS would run it.
export function openGate(filename) {
  const ext = lastExtension(filename);
  if (RISKY_EXTENSIONS.has(ext)) return { kind: ext, runs: true };
  if (INERT_EXTENSIONS.has(ext)) return null;
  return { kind: ext, runs: false };
}

// ── Error text shown to people ──────────────────────────────────────────────

/// Turn whatever the bridge threw into a sentence worth showing.
///
/// Command errors arrive as raw `Err(String)` from Rust — often an `io::Error`
/// or an `anyhow` chain carrying an absolute path through the user's home
/// directory, a temp filename, or an internal type name. Pasted into a toast
/// verbatim (`String(e)`) that is both unreadable and a small disclosure: chat
/// screenshots and bug reports then carry the local username and directory
/// layout. This keeps the part that tells the user what happened and drops the
/// part that only tells them where our code lives.
export function friendlyError(e, fallback = t("Something went wrong.")) {
  let msg = "";
  if (typeof e === "string") msg = e;
  else if (e && typeof e.message === "string") msg = e.message;
  else if (e != null) msg = String(e);

  msg = msg
    // `Error: ...`, `Uncaught Error: ...` and friends add nothing.
    .replace(/^(Uncaught\s+)?(Type|Range|Reference|Syntax)?Error:\s*/i, "")
    // Absolute paths: Windows drive letters, UNC shares, and Unix home dirs.
    .replace(/[A-Za-z]:\\[^\s"']*/g, "…")
    .replace(/\\\\[^\s"']+/g, "…")
    .replace(/(?:\/(?:home|Users|tmp|var|private)\/)[^\s"':,)]*/g, "…")
    // `at fn (file.rs:12:3)` style location suffixes.
    .replace(/\s*\bat\s+[\w:.$<>]+\s*\([^)]*\)/g, "")
    .replace(/\s*\([\w.-]+\.(?:rs|js|jsx):\d+(?::\d+)?\)/g, "")
    .replace(/\s{2,}/g, " ")
    .trim();

  if (!msg || msg === "…") return fallback;
  const known = translateKnown(msg);
  if (known !== undefined) return known;
  // Long anyhow chains read as a wall; keep the first cause, which is the one
  // that says what actually failed.
  const [first] = msg.split(/:\s(?=[A-Z])/);
  const out = (first || msg).trim().replace(/[.\s]+$/, "");
  return out ? `${out}.` : fallback;
}

const realApi = {
  authStatus: () => invoke("auth_status"),
  unlock: (password) => invoke("unlock", { password }),
  setPassword: (password) => invoke("set_password", { password }),
  changePassword: (current, next) => invoke("change_password", { current, new: next }),
  setDisplayName: (name) => invoke("set_display_name", { name }),
  exportIdentity: () => invoke("export_identity"),
  historyStatus: () => invoke("history_status"),
  setAsideHistory: () => invoke("set_aside_history"),
  exportDiagnostics: () => invoke("export_diagnostics"),
  openDataDir: () => invoke("open_data_dir"),
  // Irreversible: the backend checks the password and the typed word, deletes
  // the identity, history and saved communities, then quits.
  deleteAllData: (password, confirm) => invoke("delete_all_data", { password, confirm }),
  lockState: () => invoke("lock_state"),
  setLocked: (locked) => invoke("set_locked", { locked }),
  // Stop listening for new peers (running conversations keep going).
  stopHost: () => invoke("stop_host"),
  // Hang up a conversation and keep it (history, name, trust).
  disconnect: (id) => invoke("disconnect", { id }),
  // Refuse a caller at the safety-code prompt and block their key.
  rejectAndBlock: (id) => invoke("reject_and_block", { id }),
  listConversations: () => invoke("list_conversations"),
  // The newest `limit` messages (the bridge's own default when omitted), with
  // `total` saying how many there are.
  getConversation: (id, limit) => invoke("get_conversation", { id, limit: limit ?? null }),
  markRead: (id) => invoke("mark_read", { id }),
  // Window focus + open conversation, so the backend can tell a background
  // message from one the user is reading. Single-word params by convention.
  setPresence: (focused, chat) => invoke("set_presence", { focused, chat: chat || null }),
  // Resolves to { queued }: `true` when the peer is offline and the message
  // waits in the conversation, to be sent when they are back.
  sendMessage: (id, text) => invoke("send_message", { id, text }),
  // A waiting message: send it now (one held because the peer's key changed
  // is never sent without this), or delete it before it leaves.
  sendQueued: (id, message) => invoke("send_queued", { id, message }),
  discardQueued: (id, message) => invoke("discard_queued", { id, message }),
  sendFile: (id) => invoke("send_file", { id }),
  // File cards: open with the default app (reveal=false) or show in folder.
  // Only (chat id, message id) cross the bridge — never filesystem paths.
  // Resolves to { opened, blocked, filename }. `blocked` is set when the file
  // came from the peer and opening it would execute code — pass confirm:true
  // to go ahead once the user has been told what it is.
  openFile: (id, msg, reveal = false, confirm = false) =>
    invoke("open_file", { id, msg, reveal, confirm }),
  filePreview: (id, msg) => invoke("file_preview", { id, msg }),
  openUrl: (url) => invoke("open_url", { url }),
  listTransfers: () => invoke("list_transfers"),
  acceptTransfer: (id) => invoke("accept_transfer", { id }),
  declineTransfer: (id) => invoke("decline_transfer", { id }),
  cancelTransfer: (id) => invoke("cancel_transfer", { id }),
  getSettings: () => invoke("get_settings"),
  updateSettings: (settings) => invoke("update_settings", { settings }),
  pickDownloadDir: () => invoke("pick_download_dir"),
  startHost: (port, password) => invoke("start_host", { port, password: password || null }),
  connectPeer: (host, port, password) => invoke("connect_peer", { host, port, password: password || null }),
  listDiscoveredPeers: () => invoke("list_discovered_peers"),
  myAddresses: () => invoke("my_addresses"),
  hostViaRelay: (relay) => invoke("host_via_relay", { relay }),
  connectViaRelay: (relay, token) => invoke("connect_via_relay", { relay, token }),
  confirmFingerprint: (chatId, accept) => invoke("confirm_fingerprint", { id: chatId, accept }),
  pendingFingerprint: () => invoke("pending_fingerprint"),
  renameChat: (id, title) => invoke("rename_chat", { id, title }),
  deleteChat: (id) => invoke("delete_chat", { id }),
  listContacts: () => invoke("list_contacts"),
  removeContact: (id) => invoke("remove_contact", { id }),
  blockContact: (id) => invoke("block_contact", { id }),
  unblockContact: (id) => invoke("unblock_contact", { id }),
  // Save the person behind a verified conversation as a contact / block them.
  saveContact: (id) => invoke("save_contact", { id }),
  blockChat: (id) => invoke("block_chat", { id }),
  myInviteLink: () => invoke("my_invite_link"),
  importInvite: (link) => invoke("import_invite", { link }),
  connectContact: (id) => invoke("connect_contact", { id }),
  // Dial a conversation again at the address the user dialled to start it.
  redial: (id) => invoke("redial", { id }),
  // Communities (Party servers). Single-word command params by convention.
  // `trust` is the second step of first-join verification: false asks the
  // bridge to stop and report the server fingerprint + SAS without sending
  // the credentials; true proceeds after the user has compared them.
  // `fingerprint`: null for the first step (learn the server's identity);
  // the fingerprint the user accepted for the second, which the bridge then
  // requires the credential-bearing connection to present.
  partyJoin: (address, username, password, fingerprint = null) =>
    invoke("party_join", { address, username, password, fingerprint }),
  partyList: () => invoke("party_list"),
  partyHistory: (server, channel) => invoke("party_history", { server, channel }),
  // Load the messages before the oldest one here, for a channel or (peer) a DM.
  partyEarlier: (server, channel, peer) =>
    invoke("party_earlier", { server, channel: channel ?? null, peer: peer ?? null }),
  partyPost: (server, channel, text) => invoke("party_post", { server, channel, text }),
  partyCreateChannel: (server, name) => invoke("party_create_channel", { server, name }),
  partySendDm: (server, to, text) => invoke("party_send_dm", { server, to, text }),
  partyDmHistory: (server, peer) => invoke("party_dm_history", { server, peer }),
  partyClearError: (server) => invoke("party_clear_error", { server }),
  partyReconnect: (server) => invoke("party_reconnect", { server }),
  partySendFile: (server, channel) => invoke("party_send_file", { server, channel }),
  partySendFileDm: (server, to) => invoke("party_send_file_dm", { server, to }),
  partyDownloadFile: (server, hash, name) => invoke("party_download_file", { server, hash, name }),
  partySaved: () => invoke("party_saved"),
  partyLeave: (server) => invoke("party_leave", { server }),
  partyCreateChannelKind: (server, name, kind, members = []) =>
    invoke("party_create_channel_kind", { server, name, kind, members }),
  partyDeleteChannel: (server, channel) => invoke("party_delete_channel", { server, channel }),
  partySetChannelAccess: (server, channel, kind, members = []) =>
    invoke("party_set_channel_access", { server, channel, kind, members }),
  partySetRole: (server, member, role) => invoke("party_set_role", { server, member, role }),
  partyRemoveMember: (server, member, ban) =>
    invoke("party_remove_member", { server, member, ban }),
  partyUnban: (server, member) => invoke("party_unban", { server, member }),
  partyRefreshBanned: (server) => invoke("party_refresh_banned", { server }),
  partyDeleteMessage: (server, thread, seq) =>
    invoke("party_delete_message", { server, thread, seq }),
  partyRefreshFiles: (server) => invoke("party_refresh_files", { server }),
  partyDeleteFile: (server, hash, location) =>
    invoke("party_delete_file", { server, hash, location }),
  partyRefreshAudit: (server) => invoke("party_refresh_audit", { server }),
  partyClearNotice: (server) => invoke("party_clear_notice", { server }),
  partyShareFile: (server, hash, from, { channel = null, peer = null } = {}) =>
    invoke("party_share_file", { server, hash, from, channel, peer }),
  partySetFilePermissions: (server, hash, location, member, perms) =>
    invoke("party_set_file_permissions", { server, hash, location, member, perms }),
};

// ── Dev mock ────────────────────────────────────────────────────────────────
function makeMock() {
  const now = new Date().toISOString();
  let authState = new URLSearchParams(location.search).get("mock") || "ready";
  const mockSettings = {
    download_dir: "~/Downloads", enable_notifications: true, notification_content: "sender_only",
    enable_typing_indicators: true, auto_host_on_startup: false, listen_port: 12345, enable_upnp: false,
    auto_accept_files: false, auto_connect: false, enable_mdns: false, hide_address_on_relay: false,
  };
  // Timestamps spread over two days so the preview shows day separators,
  // grouping and relative times the way a real history does.
  const ago = (min) => new Date(Date.now() - min * 60_000).toISOString();
  const chats = {
    "11111111-1111-1111-1111-111111111111": {
      id: "11111111-1111-1111-1111-111111111111", title: "Alice", peer_fingerprint: "a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aabbccddeeff00",
      participants: [], created_at: ago(1500), is_host_placeholder: false, transport: "direct",
      messages: [
        { id: "m0a", from_me: false, content: { type: "text", text: "Are you around tomorrow? I want to walk you through the new layout." }, timestamp: ago(1450) },
        { id: "m0b", from_me: true, delivered: true, content: { type: "text", text: "Sure — morning works best for me." }, timestamp: ago(1440) },
        { id: "m1", from_me: false, content: { type: "text", text: "hey! is this thing encrypted end to end?" }, timestamp: ago(42) },
        { id: "m2", from_me: true, delivered: true, content: { type: "text", text: "yep — X25519 + AES-GCM. We compared the safety code on the call, so nobody is in the middle." }, timestamp: ago(41) },
        { id: "m2b", from_me: true, delivered: true, content: { type: "text", text: "and it goes straight from my machine to yours, no server in between" }, timestamp: ago(41) },
        { id: "m3", from_me: false, content: { type: "text", text: "slick. sending you the file now — notes are on https://example.org/roadmap" }, timestamp: ago(12) },
        { id: "m3a", from_me: false, content: { type: "file", filename: "roadmap.pdf", size: 248000, path: "/mock/roadmap.pdf" }, timestamp: ago(11) },
        // A received file the OS would *run*. It is here so the "this file will
        // run as a program" confirmation is reachable in a plain browser — the
        // double extension is the shape that actually turns up in the wild.
        { id: "m3b", from_me: false, content: { type: "file", filename: "holiday.jpg.exe", size: 8400000, path: "/mock/holiday.jpg.exe" }, timestamp: ago(10) },
        { id: "m3c", from_me: true, content: { type: "text", text: "got it, thanks! I'll read it tonight." }, timestamp: ago(2) },
      ],
    },
    "22222222-2222-2222-2222-222222222222": {
      id: "22222222-2222-2222-2222-222222222222", title: "Bob", peer_fingerprint: "ffeeddccbbaa00998877665544332211f0e1d2c3b4a5968778695a4b3c2d1e0f",
      participants: [], created_at: ago(3000), is_host_placeholder: false, transport: "relay", dial_address: "203.0.113.20:12345", messages: [
        { id: "m4", from_me: false, content: { type: "text", text: "let's verify fingerprints" }, timestamp: ago(95) },
      ],
    },
    "44444444-4444-4444-4444-444444444444": {
      id: "44444444-4444-4444-4444-444444444444", title: "Carol", peer_fingerprint: null,
      participants: [], created_at: ago(6000), is_host_placeholder: false, transport: "direct", messages: [
        { id: "m5", from_me: true, delivered: true, content: { type: "text", text: "Here's my invite link, connect whenever you're ready." }, timestamp: ago(4400) },
      ],
    },
    "33333333-3333-3333-3333-333333333333": {
      id: "33333333-3333-3333-3333-333333333333", title: "Listening :12345", peer_fingerprint: null,
      participants: [], created_at: now, is_host_placeholder: true, messages: [],
    },
  };
  const connected = { "11111111-1111-1111-1111-111111111111": true };
  const contacts = [
    { id: "c1", name: "Alice", fingerprint: "a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aabbccddeeff00", address: "192.168.1.21:12345", trust: "verified", reachable: true, relay_only: false, chat_id: "11111111-1111-1111-1111-111111111111" },
    { id: "c2", name: "Carol", fingerprint: "deadbeef01020304a5b6c7d8e9f0a1b2c3d4e5f60718293a4b5c6d7e8f90aabb", address: "10.0.0.5:12345", trust: "unverified", reachable: true, relay_only: false, chat_id: "44444444-4444-4444-4444-444444444444" },
    { id: "c3", name: "Dana", fingerprint: "0f1e2d3c4b5a69788796a5b4c3d2e1f00112233445566778899aabbccddeeff", address: "", trust: "unverified", reachable: true, relay_only: true, chat_id: null },
  ];
  // Mirrors the real bridge: unread is derived from a persisted read mark, not
  // from what the UI happened to see this session.
  const readMarks = {};
  const summaries = () => Object.values(chats).map((c) => ({
    id: c.id, title: c.title,
    // Mirrors `list_conversations`: a file's preview is its name behind a clip.
    last: c.messages.length
      ? (c.messages.at(-1).content.type === "file" ? `📎 ${c.messages.at(-1).content.filename}` : c.messages.at(-1).content.text || "")
      : null,
    last_from_me: c.messages.length ? !!c.messages.at(-1).from_me : false,
    kind: c.kind || "dm", transport: c.transport || "direct",
    connected: !!connected[c.id], ready: !!connected[c.id], placeholder: c.is_host_placeholder,
    verified: !!c.peer_fingerprint,
    messages: c.messages.length,
    dial_address: c.dial_address || null,
    // Mirrors `Chat::unread_count`: trailing peer messages past the read mark,
    // so a thread that ends with your own reply never badges.
    unread: (() => {
      const after = c.messages.slice(readMarks[c.id] ?? 0);
      let n = 0;
      for (let i = after.length - 1; i >= 0 && !after[i].from_me; i--) n++;
      return n;
    })(),
    last_at: c.messages.length ? c.messages.at(-1).timestamp : null,
    contact: contacts.some((k) => k.chat_id === c.id || (c.peer_fingerprint && k.fingerprint === c.peer_fingerprint)),
    blocked: contacts.some((k) => (k.chat_id === c.id || (c.peer_fingerprint && k.fingerprint === c.peer_fingerprint)) && k.blocked),
  }));
  const ok = async () => {};
  // ── Party (Communities) mock — a single joinable server with two channels ──
  const partyState = { servers: [], msgs: {} }; // msgs keyed by `${server}|${thread}`
  function seedParty(address, username) {
    const sid = "srv-" + Math.random().toString(36).slice(2, 8);
    const me = "mem-me";
    const gen = "ch-general", rnd = "ch-random";
    partyState.servers = [{
      id: sid, name: address.split(":")[0] || "Community", address,
      username: username || "you",
      fingerprint: "5f3a9c2e7b1d4068aa22cc55ee88ff00112233445566778899aabbccddeeff11",
      status: "joined", status_detail: null, member_id: me, last_error: null,
      // The mock signs you in as the owner so the admin surfaces are reachable
      // in a plain browser; the real server decides this, not the client.
      my_role: "owner", last_notice: null,
      channels: [
        { id: gen, name: "general", messages: 0, kind: "public", members: [], can_post: true },
        { id: rnd, name: "random", messages: 0, kind: "public", members: [], can_post: true },
      ],
      members: [
        { id: me, username: username || "you", online: true, is_me: true, dm_messages: 0, role: "owner" },
        { id: "mem-nova", username: "nova", online: true, is_me: false, dm_messages: 0, role: "member" },
        { id: "mem-kite", username: "kite", online: false, is_me: false, dm_messages: 0, role: "guest" },
      ],
      files: [
        {
          hash: "mockhash", name: "roadmap.pdf", size: 284134, mime: "application/pdf",
          uploader: "mem-nova", uploader_name: "nova", location: gen, location_name: "#general",
          is_dm: false, shared_at: Date.now() - 3600000, can_delete: true,
          can_view: true, can_download: true, can_share: true,
        },
      ],
      quota: { used: 284134, limit: 134217728, server_used: 284134, server_limit: 1073741824 },
      audit: [
        { at: Date.now() - 7200000, actor_name: username || "you", action: "channel.create", detail: "created public channel #random" },
      ],
    }];
    partyState.msgs[`${sid}|${gen}`] = [
      { sender_name: "nova", from_me: false, kind: "text", text: "welcome to the community 👋", size: null, timestamp: Date.now() - 60000 },
    ];
    partyState.msgs[`${sid}|${rnd}`] = [];
  }
  return {
    // `?mock=error` previews the unrecoverable-startup screen.
    authStatus: async () => ({
      state: authState, name: "Maya", min_password_len: 12,
      error: authState === "error" ? "Your identity file at C:\\…\\identity.json exists but could not be read." : null,
      fingerprint: "A1B2C3D4E5F6A1B2C3D4E5F6A1B2C3D4E5F6A1B2C3D4E5F6A1B2C3D4E5F6A1B2",
    }),
    unlock: async () => { authState = "ready"; },
    setPassword: async () => { authState = "ready"; },
    changePassword: async (current) => {
      // The mock has no key material; reject an obviously-empty current password
      // so the dialog's error path is exercisable in a plain browser.
      if (!current) throw new Error("Current password is incorrect");
    },
    setDisplayName: async (name) => ({ state: authState, name, fingerprint: "A1B2C3D4E5F6A1B2C3D4E5F6A1B2C3D4E5F6A1B2C3D4E5F6A1B2C3D4E5F6A1B2" }),
    exportIdentity: async () => "C:\\Users\\you\\p2pem-identity-backup.json",
    // `?mockHistory=error` previews the unreadable-history banner,
    // `?mockHistory=unsaved` the one for a history that cannot be written.
    historyStatus: async () => ({
      error: new URLSearchParams(location.search).get("mockHistory") === "error"
        ? "Unsupported history version: 9.0" : null,
      save_error: new URLSearchParams(location.search).get("mockHistory") === "unsaved"
        ? "No space left on device (os error 28)" : null,
      close_warned: false,
      path: "C:\\Users\\you\\AppData\\Roaming\\chat-p2p\\P2PEM\\data\\history.json.enc",
    }),
    setAsideHistory: async () => "C:\\Users\\you\\…\\history.json.enc.unreadable-20261103T120000Z",
    exportDiagnostics: async () => "C:\\Users\\you\\AppData\\P2PEM\\diagnostics\\bundle-mock",
    openDataDir: async () => "C:\\Users\\you\\AppData\\P2PEM",
    deleteAllData: async (password, confirm) => {
      if (confirm !== "DELETE") throw new Error("Type DELETE to confirm");
      if (!password) throw new Error("Wrong password — nothing was deleted");
    },
    lockState: async () => mockSettings._locked || false,
    setLocked: async (locked) => { mockSettings._locked = locked; },
    stopHost: async () => { for (const id of Object.keys(chats)) if (chats[id].is_host_placeholder) delete chats[id]; },
    disconnect: async (id) => { const was = !!connected[id]; connected[id] = false; return was; },
    rejectAndBlock: ok,
    listConversations: async () => summaries(),
    getConversation: async (id, limit = 300) => chats[id] && {
      ...chats[id], total: chats[id].messages.length, messages: chats[id].messages.slice(-limit),
    },
    markRead: async (id) => { if (chats[id]) readMarks[id] = chats[id].messages.length; },
    setPresence: async () => {},
    // Mirrors `send_or_queue`: live → sent; offline with a verified peer →
    // kept in the conversation, waiting; never verified → refused.
    sendMessage: async (id, text) => {
      const c = chats[id];
      const queued = !connected[id];
      if (queued && !c.peer_fingerprint) throw new Error("Not connected yet — wait for the connection before sending.");
      c.messages.push({ id: "x" + Math.random(), from_me: true, content: { type: "text", text }, timestamp: new Date().toISOString(),
        ...(queued ? { queued_for: c.peer_fingerprint } : {}) });
      return { queued };
    },
    sendQueued: async (id, message) => {
      if (!connected[id]) throw new Error("Not connected — the message will be sent when they reconnect.");
      const m = chats[id]?.messages.find((x) => x.id === message && x.queued_for);
      if (!m) throw new Error("That message is not waiting to be sent.");
      delete m.queued_for;
    },
    discardQueued: async (id, message) => {
      const c = chats[id];
      const i = c ? c.messages.findIndex((x) => x.id === message && x.queued_for) : -1;
      if (i < 0) throw new Error("That message is not waiting to be sent.");
      c.messages.splice(i, 1);
    },
    sendFile: async (id) => { chats[id].messages.push({ id: "x" + Math.random(), from_me: true, content: { type: "file", filename: "example.pdf", size: 248000, path: "/mock/example.pdf" }, timestamp: new Date().toISOString() }); },
    // Mirrors the real gate: a file *received from a peer* whose extension means
    // the OS would run it is refused until `confirm` is passed. Always answering
    // "opened" meant the confirmation dialog — the one security-critical thing
    // this screen does — could not be reached at all in a plain browser, so it
    // was only ever exercised by hand in the packaged app.
    openFile: async (id, msg, reveal = false, confirm = false) => {
      const m = (chats[id]?.messages || []).find((x) => x.id === msg);
      const filename = m?.content?.filename || null;
      const gate = m && !m.from_me ? openGate(filename) : null;
      // Revealing in the file manager launches nothing, so it is never gated.
      if (gate && !reveal && !confirm) {
        return { opened: false, blocked: gate.kind, runs: gate.runs, filename };
      }
      return { opened: true, blocked: null, runs: false, filename };
    },
    filePreview: async () => null,
    // The real bridge refuses anything that is not http(s) — `javascript:` and
    // `data:` URIs handed to `window.open` execute against the app's origin. The
    // mock refused nothing, so a regression in the calling code (linkifying an
    // attacker-supplied string, say) looked fine in a browser and only failed
    // closed once it reached the Rust side.
    openUrl: async (url) => {
      if (!isOpenableUrl(url)) throw new Error("Only http(s) links can be opened");
      window.open(url, "_blank", "noopener");
    },
    listTransfers: async () => [],
    acceptTransfer: async (_id) => {},
    declineTransfer: async (_id) => {},
    cancelTransfer: async (_id) => {},
    getSettings: async () => mockSettings,
    updateSettings: async (s) => { Object.assign(mockSettings, s); },
    pickDownloadDir: async () => { mockSettings.download_dir = "C:\\Users\\you\\Downloads"; return mockSettings.download_dir; },
    startHost: ok, connectPeer: ok, confirmFingerprint: ok,
    listDiscoveredPeers: async () => (mockSettings.enable_mdns
      ? { enabled: true, peers: [{ name: "laptop-alice", address: "192.168.1.21", port: 12345, fingerprint: "a1b2c3" }] }
      : { enabled: false, peers: [] }),
    myAddresses: async () => ({ hosting: true, local: "192.168.1.9:12345", external: null }),
    hostViaRelay: async () => "rly_" + Math.random().toString(36).slice(2, 10),
    connectViaRelay: ok,
    // `?mockVerify=1` previews the TOFU verification dialog for Bob.
    pendingFingerprint: async () => (new URLSearchParams(location.search).get("mockVerify")
      ? { chat_id: "22222222-2222-2222-2222-222222222222", peer_name: "Bob",
        // `?mockVerify=changed` previews a known contact presenting a new key.
        fingerprint: new URLSearchParams(location.search).get("mockVerify") === "changed"
          ? "0123456789abcdef".repeat(4)
          : chats["22222222-2222-2222-2222-222222222222"]?.peer_fingerprint || "ff".repeat(32),
        sas: "48-29-13 🦊 🎈 🌵" }
      : null),
    renameChat: async (id, title) => { if (chats[id]) chats[id].title = title; },
    deleteChat: async (id) => { delete chats[id]; },
    listContacts: async () => contacts,
    removeContact: async (id) => { const i = contacts.findIndex((c) => c.id === id); if (i > -1) contacts.splice(i, 1); },
    blockContact: async (id) => { const c = contacts.find((x) => x.id === id); if (c) c.trust = "blocked"; },
    unblockContact: async (id) => { const c = contacts.find((x) => x.id === id); if (c) c.trust = "unverified"; },
    saveContact: async (id) => { const c = chats[id]; contacts.push({ id: "c" + (contacts.length + 1), name: c?.title || "", fingerprint: c?.peer_fingerprint, chat_id: id, trust: "verified", reachable: false, relay_only: false, blocked: false }); return contacts[contacts.length - 1].id; },
    blockChat: async (id) => { const c = contacts.find((x) => x.chat_id === id); if (c) { c.trust = "blocked"; c.blocked = true; } },
    myInviteLink: async () => "chat-p2p://invite/eyJuYW1lIjoiTWF5YSIsImFkZHJlc3MiOiIxOTIuMTY4LjEuOToxMjM0NSJ9",
    importInvite: async () => ({
      contact: { id: "c3", name: "Imported", fingerprint: "abc", address: "1.2.3.4:12345", trust: "unverified", reachable: true, relay_only: false, blocked: false },
      signed: true,
    }),
    connectContact: ok,
    redial: async (id) => {
      if (!chats[id]?.dial_address) throw new Error("This conversation has no address to dial — send them your invite link instead");
      connected[id] = true;
      // What the real Ready does: send what was written to this same key.
      for (const m of chats[id].messages) if (m.queued_for && m.queued_for === chats[id].peer_fingerprint) delete m.queued_for;
    },
    partyJoin: async (address, username, password, fingerprint = null) => {
      if (!fingerprint) return { status: "verify", fingerprint: "aa".repeat(32), sas: "123456 🎃🎈🎁" };
      seedParty(address, username);
      return { status: "joined", server: partyState.servers[0].id, fingerprint: "aa".repeat(32) };
    },
    partyList: async () => partyState.servers,
    partyHistory: async (server, channel) => partyState.msgs[`${server}|${channel}`] || [],
    partyEarlier: async () => {},
    partyPost: async (server, channel, text) => {
      (partyState.msgs[`${server}|${channel}`] ||= []).push({ sender_name: "you", from_me: true, kind: "text", text, size: null, timestamp: Date.now() });
    },
    partyCreateChannel: async (server, name) => {
      const s = partyState.servers.find((x) => x.id === server);
      if (s) { const id = "ch-" + Math.random().toString(36).slice(2, 7); s.channels.push({ id, name, messages: 0, kind: "public", members: [], can_post: true }); partyState.msgs[`${server}|${id}`] = []; }
    },
    partySendDm: async (server, to, text) => {
      const key = `${server}|dm-${to}`;
      (partyState.msgs[key] ||= []).push({ sender_name: "you", from_me: true, kind: "text", text, size: null, timestamp: Date.now() });
    },
    partyDmHistory: async (server, peer) => partyState.msgs[`${server}|dm-${peer}`] || [],
    partyReconnect: async () => false,
    partyClearError: async (server) => { const s = partyState.servers.find((x) => x.id === server); if (s) s.last_error = null; },
    partySendFile: async (server, channel) => {
      (partyState.msgs[`${server}|${channel}`] ||= []).push({ sender_name: "you", from_me: true, kind: "file", text: "mock-file.png", size: 12345, hash: "mockhash", timestamp: Date.now() });
    },
    partySendFileDm: async (server, to) => {
      (partyState.msgs[`${server}|dm-${to}`] ||= []).push({ sender_name: "you", from_me: true, kind: "file", text: "mock-file.png", size: 12345, hash: "mockhash", timestamp: Date.now() });
    },
    partyDownloadFile: async () => { console.log("[mock] party download only works in the desktop app"); },
    partySaved: async () => [{ address: "192.168.1.20:12345", username: "you", name: "Mock Community", fingerprint: "abc123", hasPassword: true }],
    partyLeave: async (server) => { partyState.servers = partyState.servers.filter((s) => s.id !== server); },
    partyCreateChannelKind: async (server, name, kind, members = []) => {
      const s = partyState.servers.find((x) => x.id === server);
      if (!s) return;
      const id = "ch-" + Math.random().toString(36).slice(2, 7);
      s.channels.push({ id, name, messages: 0, kind, members, can_post: true });
      partyState.msgs[`${server}|${id}`] = [];
    },
    partyDeleteChannel: async (server, channel) => {
      const s = partyState.servers.find((x) => x.id === server);
      if (s) s.channels = s.channels.filter((c) => c.id !== channel);
      delete partyState.msgs[`${server}|${channel}`];
    },
    partySetChannelAccess: async (server, channel, kind, members = []) => {
      const c = partyState.servers.find((x) => x.id === server)?.channels.find((c) => c.id === channel);
      if (c) { c.kind = kind; c.members = members; }
    },
    partySetRole: async (server, member, role) => {
      const m = partyState.servers.find((x) => x.id === server)?.members.find((m) => m.id === member);
      if (m) m.role = role;
    },
    partyRemoveMember: async (server, member, ban) => {
      const s = partyState.servers.find((x) => x.id === server);
      const m = s?.members.find((m) => m.id === member);
      if (!m) return;
      s.members = s.members.filter((x) => x !== m);
      if (ban) s.banned = [...(s.banned || []), { id: m.id, username: m.username }];
    },
    partyUnban: async (server, member) => {
      const s = partyState.servers.find((x) => x.id === server);
      if (s?.banned) s.banned = s.banned.filter((m) => m.id !== member);
    },
    partyRefreshBanned: async (server) => {
      const s = partyState.servers.find((x) => x.id === server);
      if (s) s.banned ||= [];
    },
    partyDeleteMessage: ok,
    partyRefreshFiles: ok,
    partyDeleteFile: async (server, hash, location) => {
      const s = partyState.servers.find((x) => x.id === server);
      if (s) s.files = s.files.filter((f) => !(f.hash === hash && f.location === location));
    },
    partyRefreshAudit: ok,
    partyClearNotice: async (server) => {
      const s = partyState.servers.find((x) => x.id === server);
      if (s) s.last_notice = null;
    },
    partyShareFile: async (server, hash, _from, { channel = null } = {}) => {
      const s = partyState.servers.find((x) => x.id === server);
      const src = s?.files.find((f) => f.hash === hash);
      if (!s || !src) return;
      const target = s.channels.find((c) => c.id === channel);
      s.files.push({ ...src, location: channel, location_name: `#${target?.name || "?"}` });
    },
    partySetFilePermissions: async (server, hash, location, member, perms) => {
      const f = partyState.servers
        .find((x) => x.id === server)?.files
        .find((f) => f.hash === hash && f.location === location);
      if (!f || member) return; // the mock only models the default grant
      f.can_view = perms.view;
      f.can_download = perms.download;
      f.can_delete = perms.delete;
      f.can_share = perms.share;
    },
  };
}

export const api = inTauri ? realApi : makeMock();
export const onBridge = inTauri ? (event, cb) => listen(event, cb) : async () => () => {};

// ── Adapters + formatting ────────────────────────────────────────────────────
/// Parse a timestamp into a `Date`, or `null` when there isn't one.
///
/// Two traps, both of which shipped:
///
/// - `new Date("nonsense").toLocaleTimeString()` does not throw; it returns the
///   *string* "Invalid Date". A try/catch is therefore no guard at all, and the
///   words "Invalid Date" appeared next to the message text.
/// - `new Date(null)` is not invalid — it is the Unix epoch. A message with no
///   timestamp rendered as 1 January 1970 rather than as nothing.
///
/// Both read to the user as corrupted data. An absent stamp should render as an
/// absent stamp.
function parseStamp(ts) {
  if (ts === null || ts === undefined || ts === "") return null;
  const d = new Date(ts);
  return isNaN(d.getTime()) ? null : d;
}

export function fmtTime(ts) {
  // The `isNaN` check is the point, and the try/catch is not a substitute for
  // it: `new Date("nonsense").toLocaleTimeString()` does not throw, it returns
  // the string "Invalid Date". So the catch never fired and every message row
  // with an unparseable stamp rendered the words "Invalid Date" next to the
  // text — which reads as data loss, where a blank stamp reads as "no time
  // recorded". `fmtWhen` and `fmtDay` already guarded this; this one did not.
  const d = parseStamp(ts);
  if (!d) return "";
  try {
    return dateFormat("time").format(d);
  } catch { return ""; }
}

// One formatter per shape, built on first use. `toLocaleTimeString` and
// `toLocaleDateString` with an options object construct a new
// `Intl.DateTimeFormat` on every call, which is the slow path in every engine.
// It ran once per message per refresh (PERF-01), and once per conversation per
// keystroke: at 1,000 conversations that was most of the cost of typing.
// Rebuilt only when the interface language changes.
let cachedFormats = {};
let cachedFormatLocale = "";
const DATE_FORMATS = {
  time: { hour: "numeric", minute: "2-digit" },
  weekday: { weekday: "short" },
  shortDate: { month: "short", day: "numeric" },
  day: { weekday: "long", month: "long", day: "numeric" },
};
function dateFormat(kind) {
  const loc = locale();
  if (cachedFormatLocale !== loc) {
    cachedFormats = {};
    cachedFormatLocale = loc;
  }
  cachedFormats[kind] ??= new Intl.DateTimeFormat(loc, DATE_FORMATS[kind]);
  return cachedFormats[kind];
}

// Compact "last activity" stamp for the conversation list: time-of-day for
// today, weekday within the last week, short date otherwise.
export function fmtWhen(ts) {
  const d = parseStamp(ts);
  if (!d) return "";
  try {
    const now = new Date();
    if (d.toDateString() === now.toDateString()) return fmtTime(d);
    const days = (now - d) / 86400000;
    if (days < 7) return dateFormat("weekday").format(d);
    return dateFormat("shortDate").format(d);
  } catch { return ""; }
}

// Label for day separators inside a thread.
export function fmtDay(ts) {
  const d = parseStamp(ts);
  if (!d) return "";
  const today = new Date();
  const yesterday = new Date(today.getTime() - 86400000);
  if (d.toDateString() === today.toDateString()) return t("Today");
  if (d.toDateString() === yesterday.toDateString()) return t("Yesterday");
  return dateFormat("day").format(d);
}

function msgText(c) {
  if (!c) return "";
  if (c.type === "text") return c.text;
  if (c.type === "file") return c.filename;
  return c.text || "";
}

// Both adapters normalize kind/transport identically (backends emit either
// casing across summary vs detail payloads) so a conversation keeps the same
// shape whichever payload arrived last.
function normalizeKind(value) { return String(value || "dm").toLowerCase(); }
export function normalizeTransport(value) { return String(value || "direct").toLowerCase(); }

export function summaryToConv(s) {
  const transport = normalizeTransport(s.transport);
  return {
    id: s.id, name: s.title,
    last: s.last || (s.connected ? t("Connected") : s.placeholder ? t("Waiting for a peer…") : ""),
    lastFromMe: !!s.last_from_me,
    lastT: fmtWhen(s.last_at), typing: false,
    kind: normalizeKind(s.kind),
    transport,
    relay: transport === "relay" || transport === "server",
    state: connState(s.connected, s.ready, s.placeholder),
    // Only claim "verified" once the fingerprint was actually confirmed.
    trust: s.verified ? "verified" : "unverified", unread: s.unread ?? 0, placeholder: s.placeholder,
    // Accepted by the auto-trust setting: the key is pinned, but nobody
    // compared safety codes, so it must not read as verified.
    codeUnchecked: !!s.key_unconfirmed,
    // The `host:port` the user dialled to start it, for Reconnect.
    dialAddress: s.dial_address || null,
    isContact: !!s.contact, blocked: !!s.blocked,
    // The title is the name they announced themselves: marked, not trusted.
    nameFromPeer: !!s.name_from_peer,
  };
}

// A sent message that has not left this device: "waiting" goes out on its own
// when the peer is back; "held" was written to a key this conversation no
// longer trusts (the peer's key changed since), so only the user can send it.
export function queuedState(m, chat) {
  if (!m.from_me || !m.queued_for) return null;
  return m.queued_for === chat.peer_fingerprint ? "waiting" : "held";
}

// A session that exists but is not past verification on this side is still
// dialling or waiting on a safety code: "Connected" there read as reachable
// when a dial had in fact just failed. A bridge that sends no `ready` (older
// payloads, tests) counts as ready.
export function connState(connected, ready, placeholder) {
  if (placeholder) return connected ? "connected" : "hosting";
  if (!connected) return "offline";
  return ready === false ? "connecting" : "connected";
}

export function chatToContact(chat, connected, ready, awaitingPeer, nameFromPeer, reconnecting) {
  if (!chat) return null;
  const transport = normalizeTransport(chat.transport);
  return {
    id: chat.id, name: chat.title,
    state: chat.is_host_placeholder ? (connected ? "connected" : "hosting") : connState(connected, ready, false),
    // A stored peer fingerprint means TOFU verification has completed.
    trust: chat.peer_fingerprint ? "verified" : "unverified",
    codeUnchecked: !!chat.key_unconfirmed,
    fingerprint: chat.peer_fingerprint || "",
    address: chat.peer_fingerprint ? chat.peer_fingerprint.slice(0, 16) + "…" : "",
    placeholder: chat.is_host_placeholder,
    // Ready here, but they may still be checking our safety code.
    awaitingPeer: !!awaitingPeer && !chat.is_host_placeholder,
    nameFromPeer: !!nameFromPeer,
    // The connection was lost and the app keeps dialling to get it back.
    reconnecting: !!reconnecting,
    kind: normalizeKind(chat.kind),
    transport,
    relay: transport === "relay" || transport === "server",
    members: 0, typing: false,
    total: chat.total ?? (chat.messages || []).length,
    messages: (chat.messages || []).map((m) => {
      const c = m.content || {};
      if (c.type === "file") {
        // hasPath gates the open/reveal actions — a file whose location was
        // never recorded (old history) renders as a plain card.
        return { kind: "file", id: m.id, ts: m.timestamp, from: m.from_me ? "me" : "them", name: c.filename, size: fmtBytes(c.size), progress: 100, t: fmtTime(m.timestamp), hasPath: !!c.path, path: c.path ? String(c.path) : "", dir: folderOf(c.path), delivered: !!m.delivered,
          failed: !!m.failed, awaiting: !!m.awaiting_receipt };
      }
      return { id: m.id, ts: m.timestamp, from: m.from_me ? "me" : "them", text: msgText(c), t: fmtTime(m.timestamp), delivered: !!m.delivered,
        queued: queuedState(m, chat) };
    }),
  };
}
