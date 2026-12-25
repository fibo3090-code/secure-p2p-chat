# Architecture

This document describes the current codebase structure and the major runtime responsibilities.

## Workspace Layout

The project is a Cargo **workspace** of five crates so the client app, the Party
server, and the desktop shell can share code (see `docs/platform_spec.md`):

```text
core/             messenger-core   — crypto, wire protocol, identity, transport, shared types,
                                     and the Party application protocol (core::party)
app/              messenger-app    — the app core (ChatManager, PartyManager, persistence,
                                     diagnostics). No UI dependency.
client/           p2pem-classic    — the ratatui TUI and relay-server binary. No GUI toolkit.
server/           messenger-server  — the Party server (TCP listener, state, dispatcher, hub)
desktop/src-tauri p2pem-desktop     — the Tauri 2 desktop shell that bridges the same
                                     ChatManager/PartyManager to a React/Vite web UI (desktop/src/)
```

`app` depends on `core`, and both front-ends depend on `app`: the terminal client
drives the managers directly, `p2pem-desktop` wraps them in `#[tauri::command]`s.
Neither front-end depends on the other, so the desktop app links no terminal
library. The client crate/binary is still named `p2pem-classic` for
continuity, but it is now the *terminal* client; the release pipeline ships the
Tauri app as the primary product and the client binary as a secondary tool
archive. Bare `cargo build`/`test`/`run`
target `app` and `client` via `default-members`; CI builds the whole workspace with
`--workspace` (installing the WebKitGTK system libraries the desktop crate needs).

## High-Level Shape

```text
TUI (ratatui)      Tauri desktop (React webview)
       \                    /
        \                  / #[tauri::command] + events (desktop/src-tauri)
         v                v
              ChatManager
                  |
  -------------------------------------
  |        |         |        |        |
network   core    identity  transfer  persistence
```

The project is centered around `ChatManager`, which coordinates chats, contacts,
sessions, file-transfer state, toasts, and persistence. Both front-ends drive the
same `ChatManager` (and `PartyManager`) instance — the TUI holds
`Arc<Mutex<ChatManager>>` directly; the Tauri desktop shell wraps the same
`Arc<Mutex<…>>` behind commands and events.

`ChatManager` has **no UI dependencies at all**, which is what made deleting the
egui GUI a packaging change rather than a rewrite. The one thing it cannot know
on its own is what the user can see, so the shell pushes that down via
`set_ui_presence(focused, active_chat)`; without it, "notify when a message
arrives in the background" would fire for the conversation on screen.

## Directory Structure

```text
core/src/
  lib.rs          core exports and shared constants
  types.rs        shared application data structures
  util.rs         helpers and parsing utilities
  core/
    mod.rs
    crypto.rs
    framing.rs
    protocol.rs
  network/
    mod.rs          session runners re-exported for the apps
    discovery.rs    optional mDNS advertisement/browse
    nat.rs          local/public endpoint candidates for hole punching
    punch.rs        TCP simultaneous-open hole punching
    ratelimit.rs    per-IP connection budget (relay + community server)
    relay.rs        rendezvous, hole-punch coordination, bridged fallback
    session.rs
  identity/
    mod.rs          identity keypair, Argon2-wrapped private key, history key
    invite.rs       invite links (v1–v4): build, sign, parse, verify
  party/
    mod.rs          Party application protocol (shared by client + server)
  transfer/
    mod.rs
    receiver.rs     incoming file spool, size checks, finalize

app/src/
  lib.rs          module list and exports
  support.rs      diagnostics export and panic/crash support
  logbuf.rs       bounded in-process tracing buffer (Ctrl+L copy + diagnostics)
  chat_manager/   ChatManager split by concern:
    mod.rs          struct, constructor, accessors, toasts, data deletion
    connect.rs      hosting, connecting (direct/relay/contact), TOFU confirm
    contacts.rs     contact CRUD, auto-reconnect, group-chat creation
    events.rs       session-event pump (poll + handle)
    files.rs        file transfers (validate, send, receive, wire confirm)
    invites.rs      invite links + QR codes
    text.rs         text send/chunk/reassembly, typing indicators
    tests.rs        ChatManager unit tests
    adversarial_tests.rs  hostile-peer inputs against the manager
  party_manager.rs  Party server client-side state and operations
  history_blocks.rs   message blocks on disk, incremental saves
  persistence.rs
  saved_parties.rs  parties.json (pinned community fingerprints), shared by both shells
app/tests/it/     the app core's integration suite: one binary, shared harness in common.rs

client/src/
  main.rs         entry point: terminal UI + relay-server mode
  lib.rs          client exports
  colorgrid.rs    fingerprint safety-grid colours as plain (r,g,b) — toolkit-agnostic
  tui/
    mod.rs          terminal setup, the event loop, launch flags
    app/            state machine and key routing (mod.rs) + command
                    execution by area: cmd_connect, cmd_contacts, cmd_misc,
                    cmd_party
    downloads.rs    community downloads written off the UI loop
    command.rs      command language (TuiCommand) + parser + registry
    input.rs        EditableField (cursor-aware UTF-8 text editing)
    overlays.rs     modal overlays (verify, contacts, settings, etc.)
    ui.rs           frame composition (chat list, messages, toasts)
client/tests/it/   terminal-client tests: keystrokes, the real binary, the doc paths

server/src/
  main.rs         binary entry point: argument parsing and bind
  lib.rs          run_accept_loop + the module tree, so a test can stand a real
                  server up in process
  state/          PartyState
    mod.rs          members + roles, channels + access, DM threads, audit
    blobs.rs        file blobs/references, uploads, quotas
    db.rs           SQLite persistence (party.db)
    history.rs      resident history tail + paging
    write_rate.rs   per-member write rate limits
    tests.rs
  adversarial_tests.rs  hostile-client inputs against the dispatcher
  dispatch.rs     request → response/broadcast routing
  hub.rs          cross-connection broadcast fan-out
  connection.rs   per-connection handshake + serve loop
  identity.rs     persistent owner-only server identity

desktop/
  src-tauri/
    src/main.rs   the desktop binary: calls into lib.rs
    src/tests.rs  IPC-level bridge tests over Tauri's mock runtime
    src/lib.rs    the Tauri bridge core: Bridge state, run()/init, the background
                  poll loop that forwards toasts / fingerprint requests / party
                  events and persists history, and its own data dir
                  (ProjectDirs "P2PEM", P2PEM_DATA_DIR override)
    src/commands/ the #[tauri::command] handlers, grouped by concern:
                  auth.rs (identity + settings), chats.rs, connect.rs,
                  contacts.rs, party.rs (Communities + parties.json pinning)
    tauri.conf.json  window, bundle identifier, and CSP
  src/            React/Vite web UI (JSX, plain CSS, lucide-react icons)
    App.jsx       shell: onboarding/unlock gate + tab rail + list/content panes
    lib/bridge.js the JS side of the bridge (invoke wrappers + onBridge events;
                  falls back to an in-memory mock in a plain browser)
    components/   Messages, Parties, Relays, Contacts, Settings, Verify,
                  Onboarding, Creator, ChatDialogs, SafetyGrid, Toasts, ui
```

## Module Responsibilities

### `client/src/main.rs`

- parses CLI mode/launch flags
- configures tracing
- starts the ratatui TUI, or the relay server in `--relay-server` mode

### `app/src/chat_manager/`

- central application state (`mod.rs`)
- contact/chat/session mapping (`contacts.rs`, `connect.rs`)
- message routing and session-event handling (`events.rs`)
- send flows for text, typing, files (`text.rs`, `files.rs`)
- fingerprint-verification workflow (`connect.rs`, `events.rs`)
- invite links and QR codes (`invites.rs`)
- toast notifications (`mod.rs`)

### `app/src/persistence.rs`

- encrypted history serialization/deserialization
- compatibility with history versions `1.0`, `1.1` (one file) and `1.2` (index +
  blocks)
- background-save snapshot support
- loaded-config sanitization

### `app/src/history_blocks.rs`

- `history.json.enc` is the index (contacts, settings, conversations, block
  names); `history.json.enc.d/` holds the messages, one encrypted file per 512
  of one conversation. A conversation's last messages stay in the index while
  there are fewer than 64 of them, and a history that needs no block at all is
  still written as version `1.1`, which older apps read
- a block is never modified: changed blocks are written under new names, then
  the index is replaced atomically, then unnamed blocks are deleted
- each block is bound to its conversation and name (AEAD associated data); a
  missing or damaged one fails the load like a damaged index does, and nothing
  is saved over it

### `app/src/chat_manager/spool.rs`

- received file chunks go from the session task to the disk without passing
  through the UI's event poll; each holds one of `INBOUND_CHUNKS_IN_FLIGHT`
  slots until it is written, and the socket is not read while none is free, so
  a slow receiver slows the sender down instead of filling memory

### `core/src/core/crypto.rs`

- RSA helpers
- AES-GCM wrapper
- X25519 and HKDF helpers
- fingerprints
- invite-signature helpers

### `core/src/core/protocol.rs`

- protocol message definitions
- binary/plain encoding and decoding

### `core/src/core/framing.rs`

- packet framing for the TCP transport

### `core/src/network/session.rs`

- secure handshake
- session message loop
- transport replay protection
- rekey handling

### `core/src/network/discovery.rs`

- optional mDNS registration/discovery
- LAN peer advertisement and lookup

### `core/src/network/relay.rs`

- self-hosted rendezvous and packet relay server mode
- relay transport setup for WAN/NAT-constrained peers
- coordinates TCP hole punching between punch-capable peers (exchanges
  observed public endpoints + LAN candidates, collects outcome reports) and
  only bridges traffic when the punch fails; wire-compatible with pre-punch
  clients and servers
- forwards already-encrypted session traffic without terminating chat encryption

### `core/src/network/punch.rs`

- TCP hole punching engine (simultaneous open): re-binds the relay control
  connection's local port (`SO_REUSEADDR`/`SO_REUSEPORT`), listens and dials
  every peer candidate in parallel
- validates each established socket with a token-derived hello tag, then the
  host/joiner SELECT/ACK exchange deterministically picks exactly one socket
- all phases deadline-bounded; any failure falls back to the bridged relay

### `core/src/identity/mod.rs`

- identity creation and load/save
- password-based encryption
- history-key derivation
- invite generation

### `core/src/transfer/receiver.rs`

- receiving and finalizing inbound file data

### `core/src/party/mod.rs`

- the Party application protocol (requests/responses, envelopes, member/channel
  types, `Role`, `ChannelKind` access rules, file/quota/audit types) shared by
  the client and server, framed over the encrypted tunnel with a per-direction sequence
  number inside the AEAD

### `server/src/`

- the Party server: TCP accept loop, `PartyState` (members + roles, channels +
  per-channel access, DM threads, history, content-addressed file blobs with
  reference counting and quotas, an audit log, all mirrored to embedded SQLite),
  request dispatcher, cross-connection broadcast hub, per-connection serve loop,
  and a persistent owner-only identity
- **blob bytes never move under the state lock.** `dispatch::handle_request`
  decides under the lock — access control is a question about state — and
  returns a `Dispatch { deferred: Some(..) }`; `connection.rs` performs the read
  or write on `spawn_blocking` once the lock is released. Uploads are three
  phase on both the inline and the chunked path (`begin_upload` reserves the
  storage and takes the bytes, `write_staging` hashes and fsyncs with no lock
  held, `commit_upload` re-checks permission and renames into place), so one
  member's 100 MiB transfer no longer stalls every other member's messages for
  its duration

### `app/src/party_manager.rs`

- client-side Party state: connect/join (two-step, with server-identity
  verification before credentials are sent), post, DMs, channel creation and
  administration, roles, the file/Drive listing with quotas, the audit log,
  history fetch, and event polling for the Communities surfaces

### `client/src/tui/`

- ratatui interface: command mode with live autocomplete, modal overlays
  (fingerprint verification, password unlock, contacts, settings, identity,
  transfers, help), auto-scrolling message view, toast stack, and a typed
  command language that exposes every action (so the app is fully usable
  from the keyboard or driven programmatically)
- shares the same `ChatManager` backend as the desktop app, including
  fingerprint confirmation, encrypted-history persistence, and auto-rehost

### `desktop/src-tauri/src/lib.rs` (the Tauri bridge)

- wraps the same `Arc<Mutex<ChatManager>>` + `Arc<Mutex<PartyManager>>` and exposes
  every UI action as a `#[tauri::command]` (auth/unlock, conversations, connect,
  TOFU, contacts, and the Party/Communities surface); non-auth commands are gated
  by `ensure_ready()`
- runs a background poll loop that drains toasts → `toast` events, fingerprint
  requests → `fingerprint-request`, and party events → `party-updated`, **and
  persists encrypted history** (on state change, after mutations, and on window
  close)
- resolves its **own** data dir from `ProjectDirs("com","chat-p2p","P2PEM")` —
  distinct from the terminal client's `"EncryptedMessenger"` — with a
  `P2PEM_DATA_DIR` override, so the two apps are separate peers on one machine
  (which is what lets you connect them to each other for testing) rather than a
  self-connection racing on one `history.json.enc`
- is covered by an IPC-level test suite (`desktop/src-tauri/src/tests.rs`) that
  drives the real handlers through Tauri's mock runtime; CI runs it on Linux and
  macOS (see `SECURITY.md` for why Windows is skipped)

### `desktop/src/` (the React web UI)

- a React 19 + Vite app (JSX, plain CSS, `lucide-react` icons — no TypeScript or
  Tailwind) implementing the tab-rail / list / content shell from
  `docs/platform_spec.md` §10; `lib/bridge.js` calls the Tauri commands and
  subscribes to the events (falling back to an in-memory mock in a plain browser)

## Important Runtime Rules

- `ChatManager` is the source of truth for app state.
- Identity files must remain encrypted on disk.
- Signed invite generation and parsing must stay aligned.
- Protocol serialization and deserialization must stay symmetric.
- Sequence validation and transcript-bound AAD are transport invariants.

## Architecture Gaps

These are real limitations, not hidden assumptions:

- relay-assisted WAN transport exists, but every WAN path still requires someone to self-host (port forward, UPnP, or a relay)
- direct P2P has **no offline delivery**: both peers must be online at once. Only the community server buffers history
- discovery subsystem is optional and not privacy-neutral
- two front-ends (Tauri/React desktop, ratatui TUI) share backend state but not identical UX depth; the desktop app is the product and the TUI is for headless/terminal use
- the desktop crate's *bridge* is tested over mock IPC; the frontend by vitest (pure logic + jsdom component tests) and Playwright smoke tests in headless Chromium. The real Tauri webview, native dialogs and OS notifications are not driven by any test
- there is no mobile client
- **a history save writes only what changed, but still reads through all of it.**
  Messages are stored in immutable encrypted blocks of 512 beside the index (see
  `history_blocks.rs`), so a new message rewrites its conversation's last block
  and the index. Finding out *which* blocks changed serializes and hashes the
  whole history, off the state lock; saves are coalesced (`HISTORY_SAVE_MIN_INTERVAL`,
  3 s, on the desktop; the TUI autosaves only when the persisted signature moved).
  There is no retention policy, and the whole history is still held in memory
- persistence and migration are practical, but still lightweight rather than enterprise-grade
