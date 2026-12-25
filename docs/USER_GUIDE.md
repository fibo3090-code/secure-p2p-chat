# User Guide

This guide is the reference manual for installation, launch modes, everyday workflows, storage behavior, and troubleshooting.

If you want the fastest onboarding path instead of the full reference, start with [TUTORIAL.md](TUTORIAL.md).

## Installation

### Pre-built binaries

Download the latest asset from the [GitHub Releases](https://github.com/fibo3090-code/secure-p2p-chat/releases) page.

**P2PEM Desktop — this is the app.**

- Windows: `P2PEM_<version>_x64-setup.exe` (NSIS) or `P2PEM_<version>_x64_en-US.msi`
- macOS Apple silicon: `P2PEM_<version>_aarch64.dmg`
- macOS Intel: `P2PEM_<version>_x64.dmg`
- Linux: `P2PEM_<version>_amd64.AppImage` (portable) or `P2PEM_<version>_amd64.deb`

### The warning on first launch

The installers carry no paid Windows or Apple certificate, so the system warns
about an unknown publisher the first time.

- **Windows** shows "Windows protected your PC". Click **More info**, then
  **Run anyway**. A computer managed by a company or school may not offer it.
- **macOS** says Apple could not verify the app. Close the message, open
  **System Settings → Privacy & Security**, scroll down, click **Open Anyway**,
  and confirm. macOS remembers the choice.

Only do this for a file downloaded from the releases page above.
[SECURITY.md](../SECURITY.md#verifying-a-download) explains how to check one.

#### macOS says the app is damaged

Up to 1.18.0, the macOS app was published without a complete signature, and a
Mac with Apple silicon can report it as damaged, with no **Open Anyway** button.
The file is not corrupted. Install a later release when there is one. To run
1.18.0 anyway, verify the download first, then remove the mark macOS puts on
downloaded files:

```bash
xattr -dr com.apple.quarantine /Applications/P2PEM.app
```

### Other downloads

**P2PEM Tools** — only if you are running a server or prefer a terminal:
`P2PEM-Tools_<version>_<os>.tar.gz` (`.zip` on Windows) contains the terminal
client `p2pem` (which also runs a relay) and the community server `p2pem-server`.

Releases before 1.15.0 also shipped a second desktop GUI under
`P2PEM-Classic_*`. That app has been retired; install P2PEM Desktop instead.
It does **not** upgrade the old one in place, and it uses a different data
directory, so it starts with a fresh identity — export your old identity from
the classic app first if you want to keep it, then uninstall it.

### Build from source

```bash
git clone <repository-url>
cd secure-p2p-chat

# The desktop app (needs Node 20+ and the Tauri prerequisites)
cd desktop && npm ci && npx tauri build

# The terminal client + relay
cargo build --release -p p2pem-classic     # target/release/p2pem-classic[.exe]

# The community server
cargo build --release -p messenger-server  # target/release/server[.exe]
```

The crate is called `messenger-server` but the binary it builds is `server`
(`server.exe` on Windows). The P2PEM Tools archive ships the same program
renamed to `p2pem-server`, so the two are interchangeable.

### Linux build prerequisites

Only the desktop app needs system libraries (WebKitGTK, for the webview):

```bash
sudo apt-get install -y libgtk-3-dev libwebkit2gtk-4.1-dev \
  libsoup-3.0-dev librsvg2-dev libayatana-appindicator3-dev patchelf
```

The terminal client and the server need none of these.

## Launch Modes

### Desktop app

Launch it from your applications menu, or from source:

```bash
cd desktop && npx tauri dev
```

### Terminal UI

```bash
cargo run --release -p p2pem-classic
```

It drives the same core as the desktop app (same protocol, same behaviour) but
uses its own data directory, so on one machine the two are distinct peers — which
is what lets you connect them to each other for testing.

### Relay server

```bash
cargo run --release -- --relay-server --port 23456
```

When both peers support it, the relay only plays matchmaker: it gives each
side the other's addresses and the peers **hole punch** a direct TCP
connection, so chat traffic never crosses the relay. If punching fails
(strict/symmetric NAT, CGNAT), the relay transparently falls back to
forwarding the encrypted traffic. The setting
**Hide my IP address behind relays** (`:set hide-ip on` in the terminal client,
or `P2PEM_NO_HOLEPUNCH=1`) always uses the forwarding path, so the other person
never learns your address; a contact who has both an address and a relay is then
reached through the relay only. A connection without a relay always shows it.

### Useful CLI flags

- `--host`
- `--connect <host[:port]>`
- `--relay-server`
- `--host-relay <relay[:port]>`
- `--connect-relay <relay[:port]>`
- `--relay-token <token>`
- `--port <port>`

Examples:

```bash
cargo run --release -- --tui --host --port 9000
cargo run --release -- --tui --connect 127.0.0.1:12345
cargo run --release -- --relay-server --port 23456
cargo run --release -- --tui --host-relay relay.example.com:23456
cargo run --release -- --tui --connect-relay relay.example.com:23456 --relay-token mytoken
```

## First Run

On first launch the app:

- creates a local identity
- asks you to set a password
- stores the identity and history in the app data directory

Important limits:

- the password is required to unlock the identity later
- removing password protection is not supported
- if the password is lost, the identity cannot be recovered

## Everyday Workflows

### Start a direct chat on the same network

Use this when both devices can reach each other directly.

1. Host starts listening on a port.
2. Connector enters the host address and port.
3. Both sides compare the short code (six digits and three emoji) over a call
   and accept only if it matches — see [Verify a new contact](#verify-a-new-contact).
4. Chat normally.

Desktop app:

- click **New connection** in the title bar to host or connect

TUI:

```text
:host 12345
:connect 192.168.1.40:12345
```

### Use invite links

Invite links are the easiest way to hand a contact your identity details.

Current behavior:

- the app emits signed invite links
- signed invites expire 30 days after they were generated; an expired invite
  is rejected at import with a clear error - ask the sender for a fresh one
- legacy unsigned invites may still import for compatibility
- invalid addresses embedded in invites are dropped during import rather than trusted blindly

Use invite links when:

- you want fewer manual fields to copy
- you want the connector to avoid typing the address and key material by hand
- you want relay route information bundled into the invite

### Reach hosts across the internet with UPnP

If your router supports UPnP (or NAT-PMP), the app can ask it to forward your
listening port while you host, and your invite will carry the external address
— no manual port-forwarding.

- Enable it in Settings ("UPnP port mapping") or in the TUI with `:set upnp on`.
- Invites carry **both** addresses when available — the internet-reachable one
  first, your LAN one second — and the connecting side tries them in order.
  One invite therefore works for a friend across the internet *and* for a
  laptop on your own network.
- It is **off by default**: turning it on opens a port on your router and
  embeds your public IP (alongside your LAN IP) in the invites you share.
- Two protocols are tried automatically: UPnP/IGD first, then NAT-PMP (common
  on Apple and newer routers).
- It is best-effort: no gateway, the service disabled, or carrier-grade NAT all
  make it fail — you get a warning toast and LAN/relay keep working. If your
  router reports a *private* external IP (your ISP is double-NATing you), the
  app detects it and tells you to use a relay rather than handing out an
  unreachable address.
- The mapping uses a 1-hour lease that the app renews automatically while you
  host, and it removes the mapping when you stop hosting (the lease also
  guarantees the router reclaims the port even after an unclean exit).

### Use a self-hosted relay

Use this when direct TCP is inconvenient across NAT or the public internet.

Flow:

1. Start a relay server on a reachable machine.
2. Host starts a session via that relay.
3. Host shares the generated invite or relay token.
4. Connector joins through the same relay.

TUI:

```text
:host-relay relay.example.com:23456
:connect-relay relay.example.com:23456 <token>
```

Relay notes:

- the relay is self-hosted, not managed by the app project
- it forwards already encrypted session traffic
- it improves reachability, not anonymity

### Host a community (Party server)

Communities are self-hosted, multi-user rooms with channels, direct messages,
file sharing, and durable history — members who were offline catch up when they
reconnect. One person runs the server; friends join with just an address, the
community password, and a username.

Start a server:

```bash
cargo run --release -p messenger-server -- --name "Game Night" --port 12346 --password "<choose one>"
```

Options (also settable via `PARTY_NAME`, `PARTY_PORT`, `PARTY_PASSWORD`,
`PARTY_OPEN`, `PARTY_OWNER`, `PARTY_DATA_DIR` environment variables):

- `--name <NAME>` — the community name everyone sees (default: "Encrypted Messenger Party")
- `--port <PORT>` — TCP port to listen on (default: 12346, one above the app's own 12345 so both can run on one machine)
- `--password <PASSWORD>` — the password members join with. **Required**, unless
  you pass `--open`
- `--open` — run without a password, so anyone who can reach the port can join.
  The server refuses to start with neither a password nor `--open`: on a public
  address an open server is open to the whole internet
- `--owner <FINGERPRINT>` — your own identity fingerprint (desktop: Settings →
  Your identity; TUI: `:identity`). That identity becomes the owner when it
  joins, and any other owner is moved to admin — which is also how to take back
  a community whose ownership went to the wrong person
- `--retain-days <DAYS>` — delete messages and shared files older than this,
  at startup and every hour. Each channel and DM keeps its newest message. Without
  it, history is kept until someone deletes it — and everything the server keeps
  is readable by whoever runs it or gets into it
- `--data-dir <DIR>` — where the database, file store, and server identity live (default: `party-data`)

**Becoming the owner.** Being the first to join does *not* make you the owner —
that used to hand the community to whoever reached the address first. Until the
community has an owner (and unless you passed `--owner`), the server prints a
one-time **owner claim token** at startup. Join with that token typed into the
**password** field instead of the community password, and you become the owner;
the token then stops working. A restart before it is used prints a new one.
Until someone claims it, nobody can administer the community.

On startup the server prints its **fingerprint**. Share your address
(`your-ip:port`) and that fingerprint with the people you invite; their app pins
the fingerprint on first join and warns them if it ever changes.

Joining from the app is two steps, and nothing — not your username, not the
password — is sent before the second:

1. Enter the address and a username (and the password if one is set).
   The app connects only far enough to learn the server's fingerprint and
   shows it to you.
2. Check it against the fingerprint the operator gave you (the one their
   server printed at startup). Only if it matches, confirm. The app then
   joins **only if the server still presents that exact fingerprint**, and
   remembers it for next time.

- **Desktop app**: Communities tab → join form → "The fingerprint matches —
  join". Rejoining later is one click (communities are remembered).
- **TUI**: `:party-connect <host[:port]> <username> [password]`, compare the
  fingerprint it shows, then `:party-trust`.

Admins can remove or ban anyone below their own role (the cross beside a member
in the desktop app). A ban refuses that person's *identity*; on a community with
no password they can come back with a new one, so set a password if that matters.
In the desktop app, anyone can delete their own messages, and admins those of lower
roles in channels: the text is replaced by "Message deleted" for everyone, and a
file it shared is withdrawn. Nothing can recall what someone already copied.

Messages in a community are **not end-to-end encrypted**: the server stores
them and its operator can read them (see the operator notes below).

Operator notes:

- state persists under the data dir (`party.db` + `blobs/`); back it up to keep
  history
- the server can read message contents (this is the "Administered" trust tier —
  it is what enables offline delivery and history); tell your members
- members are remembered by identity fingerprint, so someone who reconnects
  keeps their username and history
- the server limits how fast each member can post, keeps only recent messages
  in memory (older ones are read from `party.db` when someone scrolls back),
  closes connections that never join within 30 seconds, and accepts at most
  512 connections at once (32 from one address)

### Verify a new contact

The app uses TOFU (trust on first use): the first connection to someone is only
protected once you have checked, out of band, that nobody is sitting in the
middle. The app makes that one short step.

When you connect to someone new, both screens show the same **short code: six
digits and three emoji**. It is derived from this connection's handshake, so an
attacker relaying between you would produce two *different* codes.

1. Call the other person (phone, video, or in person — not a chat message over
   the connection you are checking).
2. Read the digits and the emoji aloud to each other.
3. If they match exactly, accept: **The codes match** in the desktop app,
   `Ctrl+Y` in the terminal client.
4. If they differ, **Reject** (`Ctrl+N` in the terminal client). Someone may
   be intercepting the connection. Reconnect and compare again, ideally over a
   different network, and do not accept until the codes match.

Once accepted, the contact is remembered by its fingerprint and later
connections do not ask again.

**Advanced: the full fingerprint.** Under the code, the desktop app has a
"Full fingerprint (advanced)" section with the 64-character fingerprint and a
colour safety grid; the terminal client shows the grid in the same prompt, and
`:identity` shows your own. Comparing those is an equivalent, slower check of
the same thing; the short code is enough on its own.

If a known contact's fingerprint changes unexpectedly:

- stop
- do not click through casually
- verify again, with the short code over a call, before trusting the peer

### Send messages

Supported messaging behavior:

- direct encrypted text messages
- typing indicators
- large text chunking at the transport layer

The receiving peer still sees one logical message even when the sender’s transport split it into chunks.

### Send files

File transfers support files up to `10 GiB`.

Rules:

- outgoing files must exist locally
- cloud-only placeholders must be downloaded first
- received files are stored in the configured download directory
- unless auto-accept is on, an incoming file waits for you to accept it. While
  it waits, what has arrived so far sits in the download directory as a
  hidden-in-plain-sight `tmp_…` file (at most 64 MiB per conversation); it gets
  its real name only when you accept, and is deleted if you decline

If you see transfer problems:

- check disk space
- check read permission on the source path
- check write permission on the destination directory

## Desktop App Reference

### Main areas

- **Rail** (left edge): Chats, Communities, Relays, Contacts, Settings. Unread
  counts badge here, and survive a restart — anything that arrived while the app
  was closed is still marked unread.
- **List pane**: conversations, with connection state, trust badge, and last
  activity. Search filters it.
- **Chat pane**: history, composer, file transfers with progress and cancel,
  delivery receipts (a ✓ means the peer's device confirmed receipt).
- **Your avatar** (bottom of the rail): opens Settings, including the identity
  backup.

### Useful actions

- **New connection** (title bar): host, connect, or open a relay session
- **Lock** (title bar): stop accepting new peers; existing sessions keep running
- create or paste invite links (Contacts)
- export an identity backup (Settings → Your identity) — the row tells you
  whether you have ever made one
- export diagnostics, open the data folder (Settings → Support)
- change the download directory, toggle auto-accept for files
- enable auto-host on startup, auto-connect to known contacts, LAN discovery

## TUI Reference

The TUI is fully usable without the mouse, and every action also has a typed
command — so you can drive the whole app from the keyboard (or script it).

### Keys

- `:` — enter command mode (when the message box is empty or unfocused)
- `Enter` — send the message / run the command
- `Ctrl+J` — newline inside the message
- `Tab` — cycle focus: chat list → messages → input
- `↑` / `↓` — select a chat, scroll messages, or recall command history,
  depending on focus
- `PgUp` / `PgDn` — scroll the message view
- `Ctrl+L` — copy the event log to the clipboard
- `Esc` — close an overlay / leave command mode / focus the chat list
- `q` — quit (asks to confirm) when the input is not focused
- `Ctrl+C` — quit from anywhere (asks to confirm; `Ctrl+C` again confirms)
- `?` — open the help overlay
- The message view auto-scrolls to the newest message; scroll up to read
  back, and it re-sticks to the bottom when you return there.

Chat-list markers: `H` hosting · `●` connected · `○` offline · `*` unread.

Set `NO_COLOR=1` to draw without colour (bold and reverse video are kept). The
safety-code digits and emoji, and the fingerprint text, carry everything you
need to verify a contact; the coloured grid is only a visual aid.

### Command autocomplete

In command mode, start typing a command name and a popup of matching commands
appears above the input:

- `↑` / `↓` — move through the matches
- `Tab` — complete to the highlighted command
- `Enter` — run it · `Esc` — cancel

On an empty `:` prompt the menu is hidden, so `↑`/`↓` recall previous commands.

### Overlays

Some commands open a focused, keyboard-driven panel:

- **Fingerprint verification** — appears automatically on a new connection.
  Read the six-digit + emoji code aloud with your peer (the safety grid below
  it is the advanced check), then press `Ctrl+Y` to accept or `Ctrl+N` to
  reject. Plain keys (including `Enter`) do nothing,
  because the prompt can open while you are typing. `Esc` puts it away without
  answering; answer later with `:verify accept|reject`.
- **Password** — on startup, unlock an encrypted identity or set a password on
  a new one. The first-run prompt cannot be dismissed — nothing (identity or
  history) can be saved without a password — so `Ctrl+Q` quits instead.
  Change the password later with `:change-password <current> <new>`.
- **Communities** (`:party`) — `←`/`→` switch community, `↑`/`↓` pick a
  channel or a direct-message thread; its messages are shown, and
  `:party-post` writes to it.

Pasting text (bracketed paste) inserts it into the input field; a pasted
newline is never treated as `Enter`, so a pasted `:command` line is not run.
- **Contacts** (`:contacts`) — `↑`/`↓` to pick, `Enter` to connect.
- **Settings** (`:settings`) — `Enter` toggles the selected option.
- **Identity** (`:identity`), **Transfers** (`:transfers`), **Help** (`:help`),
  and the invite link panel are read-only; press `Esc` to close.

### Commands

```text
Connections
  :host [port]                              listen for an incoming peer
  :connect <host[:port]>                    connect to a hosting peer
  :host-relay <relay[:port]> [token]        host via a relay (copies an invite)
  :connect-relay <relay[:port]> <token>     connect through a relay
  :disconnect                               close the selected chat's connection (history kept)
  :stop-host                                stop listening
  :connection-password [password]           set/clear the P2P connection password
  :lock <on|off>                            refuse (on) or allow (off) new connections to this chat

Contacts & invites
  :contacts                                 open the contacts list
  :contact-add <name> <host:port> [fp]      save a contact
  :contact-connect <name|#>                 connect to a saved contact
  :contact-remove <name|#>                  delete a contact
  :contact-rename <name|#> <new name>       rename a contact
  :invite [host:port]                       generate a signed invite link
  :invite-relay <relay[:port]>              host via relay + generate an invite
  :import <invite-link>                     import an invite as a contact

Messaging & files
  :send <path>                              send a file to the selected chat
  :transfers                                show active file transfers
  :rename <title>                           rename the selected chat
  :delete                                   delete the selected chat
  :clear-history                            erase all chats and contacts
  :accept                                   accept the incoming file offer
  :decline                                  decline the incoming file offer

Party servers
  :party-connect <host[:port]> <username> [password]
                                             join a Party server
  :party                                    open the Communities pane (read threads)
  :party-trust                              join after checking the fingerprint
  :party-post <message>                     post to the thread selected in :party
  :party-dm <username|#> <message>          direct-message a Party member
  :party-create-channel <name>              create a Party channel
  :party-status                             show joined Party servers
  :party-send-file <path>                   share a file in the current channel
  :party-files                              refresh the shared-file list and your storage
  :party-download <name|hash>               save a shared file to your download folder
  :party-delete-file <name|hash>            delete a file you shared (any, as an admin)
  :party-role <username> <guest|member|admin>
                                             change a member's role (admins)
  :party-channel-access <#channel> <public|private|locked|announce> [members…]
                                             change who can read and post (admins)
  :party-delete-channel <#channel>          delete a channel and its history (admins)
  :party-audit                              show the community's activity log (admins)
  :party-kick <username>                    remove a member; they may join again (admins)
  :party-ban <username>                     remove a member and refuse their identity (admins)
  :party-unban [username]                   lift a ban, or list who is banned (admins)

Identity & security
  :identity                                 show your fingerprint + safety grid
  :verify <accept|reject>                   answer a pending fingerprint check
  :unlock [password]                        unlock a password-protected identity
  :set-password <password>                  set a password on an unprotected identity
  :change-password <current> <new>          change your password
  :history-reset                            set an unreadable history file aside
  :name <name>                              change your display name
  :backup <path>                            export an encrypted identity backup
  :wipe <password>                          delete identity, history and communities here, then quit

Settings & app
  :settings                                 open the settings panel
  :set <key> <value>                        change a setting (see below)
  :diagnostics                              export a diagnostics bundle
  :logs                                     copy the event log to the clipboard
  :help [command]                           show help
  :quit                                     save and exit (alias :q, :q! to skip confirm)
```

`:set` keys: `download-dir`, `listen-port`, `notifications`,
`notification-content` (`full|sender|hidden`), `typing`, `auto-accept`,
`auto-host` (host on the configured port once unlocked), `upnp`, `hide-ip` (always
stay behind the relay when one is used). LAN discovery
(`mdns`) and themes are desktop-app features; the terminal client has neither.
Booleans accept `on`/`off`. Example: `:set notifications off`.

History is saved automatically (encrypted) on a timer and on exit.

### When to prefer the TUI

Use the TUI when you want:

- keyboard-first operation
- a lightweight terminal session
- quick relay or diagnostics commands
- remote shell usage on a server or dev box

## Storage and Diagnostics

### What is stored locally

- encrypted identity material
- encrypted chat history
- contact trust state
- configuration
- diagnostics and crash logs under the app data area

### Resetting local state

- **Desktop app:** Settings → Support → **Delete all data**. Enter your password
  and type `DELETE`; the app removes your identity, encrypted history, saved
  communities and diagnostics from this device, then quits. It cannot be undone.
- **Terminal client:** `:wipe <password>`, then `Ctrl+Y` to confirm.
- Files you downloaded and identity backups you exported are not touched —
  delete those yourself.
- **Uninstalling does not remove your data** on any platform. Delete all data
  first, or remove the folder below by hand.

Where each app keeps its data:

| | Desktop app (`P2PEM`) | Terminal client (`EncryptedMessenger`) |
|---|---|---|
| Windows | `%APPDATA%\chat-p2p\P2PEM\data` | `%APPDATA%\chat-p2p\EncryptedMessenger\data` |
| macOS | `~/Library/Application Support/com.chat-p2p.P2PEM` | `~/Library/Application Support/com.chat-p2p.EncryptedMessenger` |
| Linux | `~/.local/share/p2pem` | `~/.local/share/encryptedmessenger` |

The desktop app's web view also keeps a small profile (UI preferences such as
the theme, no messages) under the platform's per-app WebView folder
(`%LOCALAPPDATA%\com.chat-p2p.p2pem` on Windows,
`~/Library/WebKit/com.chat-p2p.p2pem` on macOS,
`~/.local/share/com.chat-p2p.p2pem` on Linux).

### Where diagnostics go

Diagnostics bundles are written under the app data area. Export them before reporting bugs.

Do not share:

- private keys
- raw identity secrets
- passwords

### Crash and support data

The app also supports panic/crash logging to help support and debugging.

## Troubleshooting

### Cannot connect

- verify the host is actually listening
- verify the address and port
- check local firewall rules
- confirm both peers can route to each other
- for WAN use, prefer a self-hosted relay or a VPN/overlay network if direct TCP is difficult

### Messages are not delivering

- check the connection status
- reconnect manually if needed
- copy the event log (`Ctrl+L` in the terminal client) or export a diagnostics bundle (`:diagnostics`, or Settings → Diagnostics in the desktop app); a relay server logs to its stderr, filtered by `RUST_LOG`
- if one side is much older, large-message chunking compatibility may be involved

### Fingerprint changed

- treat it as a real security event
- do not accept it automatically
- verify again through a trusted external channel: compare the short code
  (six digits and three emoji) over a call, as for a new contact

### History does not load

- verify you used the correct password
- confirm the encrypted history file still exists. It is `history.json.enc`
  **and** the folder `history.json.enc.d` beside it, which holds the messages of
  longer conversations: back up, move or restore the two together
- inspect diagnostics and crash logs if the app terminated unexpectedly

### TUI looks wrong

- use a modern terminal
- ensure a monospace font is active
- enlarge the terminal window

### File transfer fails

- confirm the source file is fully local
- confirm the download directory is writable
- retry with a smaller file to separate permission issues from long-transfer issues

## Platform Notes

### Windows

- published installer releases are available
- Bonjour may be required for mDNS discovery support

### Linux

- `.AppImage` (portable) and `.deb` releases are published
- building the desktop app from source needs the WebKitGTK packages listed under
  [Linux build prerequisites](#linux-build-prerequisites); the terminal client
  and server need none
- `avahi-daemon` may be required for mDNS discovery workflows

### macOS

- separate Intel and Apple Silicon DMGs are published
- Bonjour is built in
- the app is not notarized by Apple, so macOS asks you to approve it once: see [The warning on first launch](#the-warning-on-first-launch)

