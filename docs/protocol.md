# Protocol Specification

This document describes the current wire behavior of the application. It should only describe shipped runtime behavior, not roadmap ideas.

## Constants

```rust
PORT_DEFAULT: 12345
MAX_PACKET_SIZE: 8 MiB
FILE_CHUNK_SIZE: 64 KiB
MAX_TEXT_MESSAGE_BYTES: 64 KiB   // cap on ONE Text frame, and the threshold
                                 // above which a message is chunked.
                                 // NOT a cap on a message — see below.
TEXT_CHUNK_BYTES: 48 KiB         // bytes per TextChunk (headroom for metadata)
MAX_TEXT_CHUNKS: 512             // so one message tops out near 24 MiB
MAX_CONCURRENT_PARTIAL_TEXT_PER_CHAT: 16
MIN_PASSWORD_LEN: 12             // enforced in Identity::encrypt, not the UI
AES_KEY_SIZE: 32
AES_NONCE_SIZE: 12
AES_GCM_TAG_SIZE: 16
REKEY_NONCE_SIZE: 16             // HKDF salt carried by a Rekey message
RSA_KEY_BITS: 2048
HANDSHAKE_TIMEOUT_SECS: 15
MAX_FILE_SIZE: 10 GiB
```

Party server input caps (`server/src/state/mod.rs`), enforced server-side:

```rust
MAX_USERNAME_CHARS: 32
MAX_CHANNEL_NAME_CHARS: 64
MAX_MESSAGE_TEXT_BYTES: 64 KiB   // channel and DM text
MAX_CONCURRENT_UPLOADS: 4        // chunked uploads in flight per member
```

Party file constants (`core/src/party/mod.rs`):

```rust
MAX_INLINE_FILE_BYTES: 4 MiB     // PostFile / SendFileDm / DownloadFile
PARTY_CHUNK_BYTES: 256 KiB       // UploadChunk / FileChunk payload
MAX_PARTY_FILE_BYTES: 100 MiB    // any one file, inline or chunked
MAX_HISTORY_BATCH: 200           // envelopes per History page
```

## Cryptographic Summary

- Session establishment: X25519 ECDH
- Key derivation: HKDF-SHA256
- Transport encryption: AES-256-GCM
- Long-term identity keys: RSA-2048 (the fingerprint TOFU pins is derived from it)
- Identity proofs: Ed25519 when both peers offer it, RSA-PSS with SHA-256
  otherwise — see "Identity proof signatures" below
- Chat history encryption: ChaCha20-Poly1305

## Framing

Packets use a 4-byte big-endian length prefix followed by payload bytes.

```text
length (u32, big endian) || payload
```

Oversized packets are rejected.

## Handshake

### Protocol generation

Current peers announce version **6** and accept `>= 3`; two peers speak the
lower of their versions. v6 makes the identity proof sign the whole exchange
(see [IdentityProof](#identityproof)) and the connection-password proof slow to
guess (below). v5 made the client prove that password instead of sending it. v4
adds the
ephemeral-key commitment (step 2 below); with a v3 peer on either side it is
skipped and the handshake otherwise proceeds as before, but **no safety code is
shown** (`sas` is empty): the version is announced in clear, so anyone on the
path can force this case, and the code can then be made to match. Both apps say
so and ask for the full fingerprint instead.

Handshake and password-gate packets are refused above 16 KiB.

### Handshake flow

1. Exchange protocol versions in plaintext (host first). Each side then knows
   both versions; the commitment below is used when both are `>= 4`.
2. Exchange X25519 ephemeral public keys in plaintext. **v4:** the client
   first sends `SHA-256("p2pem-v4-ephemeral-commitment" || E_client)` (32
   bytes); the host sends `E_host` only after receiving it; the client then
   reveals `E_client`, and the host refuses the session unless it matches the
   commitment. Each side rejects an all-zero peer key on parse and a
   non-contributory shared secret at agreement (low-order-point guard,
   RFC 7748 §6.1).
3. Derive a shared session key using HKDF-SHA256.
4. Establish encrypted transport with AES-256-GCM.
5. Exchange encrypted `IdentityProof` messages inside that tunnel.
6. Verify the peer's identity signature.
7. Optional connection-password gate (see below).
8. Confirm the peer fingerprint (TOFU) before surfacing the session. Both
   ends also derive a **Short Authentication String** (see below) so users
   can compare a short code instead of the full fingerprint.
9. Enter the message loop.

### Short Authentication String (SAS)

Alongside the 64-char fingerprint, both peers derive an identical SAS from the
handshake transport AAD (itself the transcript hash), via
`HKDF-SHA256(info = "p2pem-sas-v1")`: six decimal digits (`NN-NN-NN`) plus
three emoji from a fixed 32-entry table (~35 bits shown). It is bound to the
transcript — both versions and both ephemeral keys — so an active MITM runs
two *different* handshakes and the two victims see two *different* SAS values
unless the attacker can make them collide.

The v4 commitment is what stops that. Without it the attacker, after seeing
one victim's ephemeral key, could try keys of its own on the other connection
until the codes matched (about 2^20 tries for the six digits — under a second
— and about 2^35 for the whole code). With the client committed before the
host reveals its key, each half of an interposed session fixes the attacker's
key before the code it must match is known, so it gets one guess per attempt.
Against a v3 peer there is no commitment, which is why no code is shown. Reading the code aloud over any
out-of-band channel (a call, in person) therefore detects interception with
far less friction than a full-fingerprint compare. The SAS is display-only
verification aid: it is never sent on the wire, and trust is still pinned by
TOFU on the identity fingerprint. The derivation and emoji table are frozen
(a known-answer test guards them) because both peers must compute byte-for-byte
identical strings.

### Connection password (optional)

When the host is configured with a connection password, an extra step runs inside
the established, transcript-bound tunnel *after* identity verification and *before*
the peer is surfaced for fingerprint confirmation:

- The host sends an encrypted one-byte flag indicating whether a password is required.
- The client replies with a *proof*, never the password. **v6:**
  `Argon2id(password, salt = SHA-256("p2pem-v6-connection-password-proof" ||
  transport_aad), m = 19 MiB, t = 2, p = 1, L = 32)`
  (`session::slow_password_proof`). An empty payload when no password is
  required.
- The host compares in constant time. It still admits older clients: a v5 one by
  its proof, `HKDF-SHA256(salt = "p2pem-v5-connection-password-proof" ||
  transport_aad, ikm = password, info = "client", L = 32)`, a v4 one by the
  password itself, which exposes only that client. A mismatch (or a missing
  password) aborts the session before any TOFU prompt. Both proofs are pinned by
  known-answer tests.

The gate runs before the user has compared the safety code, so the peer may be
posing as the host. Sending the password there — as every client before v5 did —
handed it to anyone who could impersonate the host (a malicious relay, a spoofed
invite address, a LAN attacker), who then used it on the real one (audit
CRYPTO-05). The proof is bound to this handshake's transcript, which a man in the
middle cannot share with the real host (it runs two handshakes), so it cannot be
relayed. A fake host can still test guesses offline: the v5 proof allowed that at
hash speed, v6 makes each guess an Argon2id run, which slows guessing but does
not save a short password: the app does not generate one, so whoever picks it
should make it long and random. **Downgrade:** a fake host could
simply announce an older version, so a v6 client answers no older host that asks
for a password — it sends an empty reply and reports that the host must be
updated. When the host has no password configured, the flag is `0` and the
exchange is a no-op.

### Transcript binding

The runtime binds encrypted identity proofs and transport packets to the handshake transcript using AAD derived from the transcript hash.

That means:

- ciphertext from one transcript does not authenticate under another
- stripping AAD causes decryption failure

### IdentityProof

The proof contains:

- `public_key_pem`
- `signature`
- `version`
- `chat_id`
- `signature_scheme`

What is signed, from **v6** (`session::identity_digest`):
`SHA-256("p2pem-v6-identity-proof" || 0x00 || role || scheme || len(host_offer) ||
host_offer || len(client_offer) || client_offer || identity_proof_aad)`, with
role 0 for the host and 1 for the client, `u32` big-endian lengths, and an AAD
that carries the transcript hash (both versions, both ephemeral keys). A proof is
therefore valid for one exchange in one direction, and altering either scheme
offer on the path breaks it. With an older peer both sides sign
`SHA-256("IDENTITY_PROOF" || own_ephemeral)`, as before.

Current runtime support:

- the wire keeps `signature_scheme`, and peers negotiate it: `negotiate_signature_scheme`
  picks **Ed25519** when both sides advertise it and falls back to **RSA-PSS**.
  See "Identity proof signatures" below for the binding that makes the Ed25519
  subkey speak for the RSA identity

## Message Types

Runtime messages include:

- `Version`
- `EphemeralKey`
- `SupportedSignatureSchemes`
- `Text`
- `TextChunk`
- `FileMeta`
- `FileChunk`
- `FileEnd`
- `FileCancel` (binary tag 12) — aborts the in-flight transfer on the chat;
  sent by either the sender or the receiver. The peer stops streaming (sender)
  or discards the partial temp file (receiver). Shares the per-session
  replay-protected sequence space like every other framed message.
- `Ping`
- `TypingStart`
- `TypingStop`
- `Rekey`
- `Ack`
- `Profile` (binary tag 14) — the sender's display name; see
  [Display names](#display-names).
- `Bye` (binary tag 15) — the sender is ending the session on purpose; see
  [Ending a session](#ending-a-session).
- `Presence` (binary tag 16) — "still here", with the interval it repeats at;
  see [Presence](#presence).

## Replay Protection

Application messages carry sequence numbers.

The transport rejects messages that are:

- duplicated
- older than the last accepted sequence
- out of order

Handshake-only messages without sequence numbers bypass that validation.

## Large text messages

Text larger than `TEXT_CHUNK_BYTES` (48 KiB) is split by the app layer into
`TextChunk` messages (`message_id`, `chunk_index`, `total_chunks`, `text_part`) and
reassembled by the receiver into one logical message. Each chunk carries its own
`seq`, so replay protection covers chunks exactly like file chunks.

**The limits here are easy to misread, and this document used to state one of
them wrongly.** `MAX_TEXT_MESSAGE_BYTES` (64 KiB) is **not** a cap on a message.
It is two other things: the cap on a single `Text` *frame*, and the threshold
above which a message is chunked instead. The real ceiling on one message is
`MAX_TEXT_CHUNKS` × `TEXT_CHUNK_BYTES` — 512 × 48 KiB, or about **24 MiB** —
enforced symmetrically, refused both on send and on decode. Anyone sizing a
buffer or reasoning about memory from the 64 KiB figure alone is out by a factor
of 384.

Reassembly is bounded twice more, because a cap on one message is not a cap on
what a peer can make you hold: `MAX_CONCURRENT_PARTIAL_TEXT_PER_CHAT` (16)
partial messages per chat, and a 120-second timeout on each. Without those a
peer could open buffers and simply sit on them.

Every peer-supplied string is decoded **strictly**: invalid UTF-8 is refused, not
repaired. `String::from_utf8_lossy` expands each invalid byte to three, and every
cap above counts *wire* bytes, so lossy decoding let a 64 KiB frame become 192
KiB in memory and the 512-chunk ceiling admit roughly 72 MiB against a documented
24 MiB. It also made the decoder accept frames its own encoder could not
reproduce. See `decode_text` in `core/src/core/protocol.rs`.

## Delivery receipts

`Ack { acked_seq, seq }` acknowledges that the frame the peer sent with
transport sequence `acked_seq` was received and **saved**: a text message
written to the history file (the single `Text` frame, or the final `TextChunk` of a
large one), or a file finalized on disk (`FileEnd` — for a gated transfer the
receipt is sent only when the user accepts it). The sender correlates the
receipt via the wire seq its session loop stamped on the outgoing frame and
marks the message `delivered`.

The receipt waits for the history to be written, not only updated in memory:
sent on arrival, it was false for any message lost in a crash before the next
save, and the sender had no reason to send it again.

A text with no receipt when the session ends (or when the app next starts) is
sent again on the next session with the same key, with the **same
`timestamp`**. That timestamp, in milliseconds, is unique within a sender's
side of a conversation, so the receiver recognises a text it already holds
(same non-zero `timestamp`, same content): it acknowledges the new frame and
shows nothing. A peer that has written to us and never sent `Ack`, `Profile`,
`Bye` or `Presence` predates receipts and gets no resends.

`Ack` carries its own `seq` and shares the session sequence namespace, so it
is replay-protected like every other frame. Peers that predate the variant
drop the unknown tag; since replay validation only requires strictly
increasing sequences (gaps are fine), interoperability is unaffected — the
sender's messages simply never show as delivered.

## Display names

`Profile { name, seq }` (binary tag 14: `u64 seq`, then a `u32`-length-prefixed
UTF-8 name of at most `MAX_PROFILE_NAME_BYTES` = 256 bytes, decoded strictly)
carries the name the user picked for themselves. Each side sends it once its
own user has accepted the peer's key (on `SessionEvent::Ready`), and again
whenever the user renames themselves; a placeholder name a shell assigned
before the user chose one (`User`, `TUI_User`) is never sent.

The receiver reduces the name with `util::clean_display_name` (invisible and
text-direction characters dropped, whitespace collapsed, at most 48
characters) and stores it on the conversation as `peer_name`. It names the
conversation unless the user renamed it or a saved contact holding that key
has a name. It is **self-asserted and display only**: it never feeds a trust
decision — the SAS and fingerprint do that.

Like `Ack`, it shares the session sequence namespace, and a peer that
predates it (1.18.0 and earlier) drops the unknown tag without ending the
session, so no protocol version bump is needed: that peer simply keeps
showing an address or a key prefix.

## Ending a session

`Bye { seq }` (binary tag 15: a `u64 seq`, nothing else) is the last frame a
peer writes when it ends a verified session on purpose: the user closed the
conversation, or quit the app (the desktop app on window close and the
terminal client on quit send it to every verified session and give them a
moment to write it). The session loop ends right after writing it; the
receiver reports it to the app and stops reading.

It exists because a closed socket proves nothing about *who* closed it: an
EOF, a reset or a frame cut in half look the same whether the peer quit or
an attacker on the path injected an RST. `Bye` travels inside the AEAD and
under the session's sequence numbers, so only the peer can send it and a
captured one cannot be replayed into another session. The app says "X
disconnected" for a session that ended with it, and "Connection to X lost"
for a verified session that ended without it.

A peer that predates it (1.18 and earlier) never sends it, so its quitting
reads as a lost connection; it drops the unknown tag harmlessly when it
receives one. No protocol version bump is needed.

## Presence

`Presence { seq, interval_secs }` (binary tag 16: a `u64 seq`, then a
`u32 interval_secs`, big-endian) is the first frame each side sends once the
session is verified. It announces how often the sender writes *something* while
idle (15 seconds). From then on the receiver ends the session, as a lost one,
after four of those intervals of silence, never less than one minute nor more
than the 300 seconds granted to a peer that announces nothing. The same silence
ends a session whose own write is stuck, which TCP alone would keep retrying
for a quarter of an hour.

Peers that predate it drop the unknown tag and keep the 300-second window.
The app also reads it as proof that the peer's user accepted this session.

## One session per peer

When a peer proves a key another live session already proved, one of the two
ends quietly. The newer one stays: a peer that connects again has lost the old
connection, noticed here or not. If the two were dialled in opposite directions
within 15 seconds, both users dialled at once; both sides then keep the session
dialled by the peer with the lexicographically lower fingerprint, so they agree
without a message. This decides only which connection carries the conversation:
the one kept goes through the ordinary key checks and warnings.

## Rekeying

The transport rotates the session key automatically during the message loop
(`core/src/network/session.rs`):

- **only the host initiates** a rekey (deterministic single initiator): after
  `REKEY_MESSAGE_COUNT` (100) messages or `REKEY_TIME_INTERVAL` (5 min), the host
  sends a `Rekey { nonce, seq }` carrying a fresh `REKEY_NONCE_SIZE` (16-byte) salt.
  A single initiator rules out both sides rotating in the same round trip. The
  host rekeys on its keep-alive tick too, so a host that is only receiving still
  rotates on schedule.
- both peers independently derive the next key as
  `rekey_session_key(current_key, nonce)` (HKDF), and all subsequent frames use it
- the `Rekey` frame shares the session `seq` namespace (so it is replay-protected)
  and is consumed by the transport — it is never surfaced to the application
- the initiator applies the new key immediately after sending (the frame itself is
  encrypted under the old key); the receiver switches on receipt
- **In-flight old-key frames:** because the peer keeps sending under the old key
  until it processes the `Rekey`, the receiver retains the *previous* key and
  tries it as a fallback when the current key fails to decrypt. The retained key
  is dropped as soon as a frame decrypts under the current key (proof the peer
  has switched). This bounded dual-key window is what prevents the rotation from
  dropping the session on either the simultaneous-initiation path or the
  old-key-still-in-flight path; a frame that decrypts under *neither* key is
  treated as genuine desync/tampering and fails the session closed.
- **Limitation:** rekeying folds in no new DH material, so this provides forward
  secrecy but **not** post-compromise security — see `SECURITY.md`.

## Invite Links

### Legacy v1

Format:

```text
chat-p2p://invite/<base64_json>
```

Properties:

- unsigned
- still accepted for compatibility
- should not be emitted by current UI flows

### Signed v2/v3/v4

Format:

```text
chat-p2p://invite/v2/<url_safe_base64_json>
```

The URL prefix is `v2` for all signed invites. The **payload** carries its own
`version` field: `2` for a direct invite, `3` when the invite embeds a relay
route (`relay_server`/`relay_token` present), `4` when it carries several
direct-connect candidate addresses (`addresses` present). References to
"v3/v4 invites" elsewhere in the docs mean this payload version — the URL
format is unchanged, so older parsers reject newer payload fields gracefully
rather than failing on an unknown URL prefix.

Payload fields:

- `version` (`2` direct, `3` relay-routed, `4` multi-address)
- `timestamp`
- `nonce`
- `name`
- `address` (primary/first candidate — what pre-v4 clients connect to)
- `fingerprint`
- `public_key`
- `relay_server` (optional, payload v3)
- `relay_token` (optional, payload v3)
- `addresses` (optional, payload v4): all direct-connect candidates in
  priority order (e.g. UPnP external address first, LAN second); peers try
  them in turn with a bounded per-attempt timeout. **Serialization rule:**
  the field is omitted entirely when it would carry fewer than 2 entries,
  and both the generator and verifier use the same omit-when-empty rule so
  invites minted before this field existed re-serialize byte-identically
  and their signatures keep verifying.

Wrapper fields:

- `payload`
- `signature`

Current verification behavior:

- the payload is serialized using the app’s `serde_json::to_string()` representation
- the RSA-PSS signature is verified against those exact bytes
- the signed timestamp is enforced: future-dated invites (beyond clock skew)
  and invites older than the expiry window are rejected
- invalid addresses are dropped during import rather than trusted blindly;
  candidate lists are deduplicated preserving order
- relay route data is preserved when present in a signed invite

## Relay Rendezvous and Hole Punching

The relay control protocol (`core/src/network/relay.rs`) runs over the same
length-prefixed framing, carrying bincode-encoded enums. Because bincode
encodes the variant index, **new variants are append-only**.

Requests (client → server): `Host { token }` / `Join { token }` (legacy,
always bridged) and `HostV2 { token, punch }` / `JoinV2 { token, punch }`
(punch-capable; `punch.local_addrs` lists LAN candidates as `ip:port`,
already carrying the punch source port). Responses (server → client):
`Waiting`, `Paired`, `Error(String)`, `PunchStart { peer_public,
peer_locals }` and `PunchConfirmed` (appended last). After a `PunchStart`,
each client answers with a `PunchOutcome { success }` report.

Flow:

1. Both peers register with the same 32-hex-char token. The server observes
   each peer's public endpoint from the control connection's source address —
   it is never self-reported.
2. If **both** registered punch-capable, the server sends each side a
   `PunchStart` with the other's observed public endpoint and LAN candidates,
   then waits (bounded) for both `PunchOutcome`s. Peer-listed LAN
   candidates that no other machine could have — loopback, unspecified,
   link-local, broadcast — are never dialled (audit NET-16). An IPv4-mapped
   IPv6 candidate (`::ffff:a.b.c.d`) is judged and dialled as the IPv4
   address it names: a dual-stack socket would reach `::ffff:127.0.0.1` on
   the host's own loopback.
3. Each peer re-binds the control connection's local port
   (`SO_REUSEADDR`/`SO_REUSEPORT`; the control connection itself is dialed
   from a reuse-enabled socket), listens on it, and dials every candidate in
   parallel with retries — a TCP simultaneous open. Every established socket
   is validated by exchanging a 25-byte hello: magic `P2PPNCH2` (8) + role
   byte (1; host=0, joiner=1; must differ) + tag (16, first 16 bytes of
   `SHA-256("p2pem-punch-v2|" || role byte || "|" || token)`, the **sender's**
   role). Each side checks the tag for the other role, so a hello echoed back
   by a stranger who connected first does not validate (v1 sent one tag both
   ways and could be reflected — audit NET-08). A v1 peer fails on the magic
   and the pair is bridged. The host then sends `0xA5` (SELECT) on its chosen
   socket and the joiner confirms with `0x5A` (ACK), so both ends provably
   settle on one connection.
4. **The server's verdict decides, not either side's own result.** Both
   reports `success: true` → the server sends `PunchConfirmed` to both and
   drops the control connections; the session runs on the punched socket
   (peer label `p2p:<addr>`). Anything else → `Paired` to both and the bytes
   are bridged (`copy_bidirectional`; peer label `relay:<server>`). A client
   whose own punch succeeded therefore waits for the verdict and, on
   `Paired`, drops its direct socket and takes the bridge: over a slow link
   one side's selection can time out after the other's completed, and a
   client that left on its own success stranded the other bridged to a
   closed connection (audit NET-15). A server from before `PunchConfirmed`
   closes the control connection after a two-sided success, which a client
   reads the same way.

The relay drops a registration after its own wait limit (five minutes). A
host that is still waiting registers the same token again, so a code the user
shared keeps working for as long as they host.

The punch hello tag is rendezvous pairing, not authentication: whichever
socket wins carries the full v3 handshake (ECDH, identity proof, TOFU).
Compatibility: a legacy peer simply gets the bridged path (the server never
starts a punch phase unless both sides are capable); a legacy *server* drops
the unknown V2 variant, which new clients detect (connection closed before
any response) and silently re-register in legacy mode. To keep that detection
unambiguous, a new server acknowledges every accepted join with an immediate
`Waiting` frame before handing the socket to the host — so a later disconnect
(e.g. the host vanished at the rendezvous) is treated as a genuine failure
rather than mistaken for a legacy server and pointlessly retried.
`P2PEM_NO_HOLEPUNCH=1` disables punching client-side.

## Identity proof signatures

The proof that binds an ephemeral key to an identity is signed with **Ed25519**
when both peers offer it, and **RSA-PSS** otherwise. Peers exchange
`SupportedSignatureSchemes` before the tunnel is established and take the
strongest common one; a peer that offers only RSA-PSS still connects.

**The identity is still the RSA key.** `IdentityProof.public_key_pem` carries
it, and the peer fingerprint — what TOFU pins — is derived from it exactly as
before. The Ed25519 key is a *subkey* of that identity, derived from the RSA
private key with HKDF-SHA256 under the frozen label
`p2pem-ed25519-identity-subkey-v1`, so it is deterministic per identity and no
keystore change was needed.

An Ed25519 proof therefore carries two extra fields:

- `ed25519_public` — the 32-byte subkey used to sign.
- `ed25519_binding` — an RSA-PSS signature by the identity over
  `SHA-256("P2PEM_ED25519_BINDING_V1" || subkey)`.

The verifier checks the **binding first**: an unbound subkey proves only that
somebody holds *some* Ed25519 key, which is not an identity, and accepting one
would let an attacker pair a replayed `public_key_pem` — and so a trusted
fingerprint — with a signing key of their own. Both fields default to absent, so
proofs from peers that only do RSA-PSS parse unchanged.

Both labels are frozen: changing either changes every derived key or invalidates
every binding peers have already seen.

## Party (Communities) protocol

Rides *on top of* an established v3 tunnel to a community server: the handshake
authenticates and encrypts the channel, and these frames carry the application
semantics. Defined in `core/src/party/mod.rs`, shared verbatim by client and
server. All frames are bincode-serialized `PartyRequest` / `PartyResponse`.

### Framing and replay protection

Every Party frame carries an 8-byte big-endian sequence number **inside** the
encryption, so it is covered by the AEAD tag:

```text
encrypt(seq_be_u64 || bincode(message), aad = transport_aad)
```

Each direction of each connection keeps its own `FrameSeq`. A frame whose
sequence does not *advance* the counter is rejected and the connection drops.
Without this an on-path attacker could replay a captured `PostMessage` — or a
server's `Message` broadcast — and both ends would accept it as new.

### Authorization model

- **`Role`** — `Guest < Member < Admin < Owner`, ordered so checks read as
  `role >= Role::Admin`. Every new identity joins as a Member; **being first
  grants nothing**. The Owner is the identity that joins presenting the
  server's one-time owner claim token in `Join.password` (printed at startup
  while there is no Owner, consumed on use), or the one named by the server's
  `--owner <fingerprint>`. A role may only be granted strictly below the granter's
  own, the owner is never demoted, and a second owner is never created. The
  current Owner, recognised by the fingerprint proven in the handshake, may
  `Join` without the password (they joined with a one-time token, so their app
  has none to keep); everyone else, a former Owner included, needs it.
- **`ChannelKind`** — `Public` (all read/write), `Locked` and `Announce` (all
  read, admins write), `Private` (only the channel's `members` list, plus admins).
  `ListChannels` is filtered per member, so a private channel does not reveal its
  existence to a non-member.
- **Files** are access-checked at the *download* endpoint against the `file_refs`
  table: a member may fetch a blob only if at least one surviving reference to it
  grants them `download` under the [per-file permission](#per-file-permissions)
  rules. Unknown and forbidden give the same answer (`UNKNOWN_FILE_ERROR`), so
  the endpoint never reveals a file's existence.

### Requests

Every `PartyRequest` variant, in wire order (the number is the bincode variant
index):

| # | Variant | Purpose |
|---|---------|---------|
| 0 | `Join { username, password }` | Join with a username and the optional server password. Must come first; one per connection. |
| 1 | `ListMembers` | Member directory (`Members`). |
| 2 | `ListChannels` | Channel list, filtered for the caller (`Channels`). |
| 3 | `PostMessage { channel, text }` | Post text to a channel. |
| 4 | `FetchHistory { channel, since_seq }` | Channel history after `since_seq` (paged). |
| 5 | `SendDm { to, text }` | Direct message to a member. |
| 6 | `FetchDmHistory { with, since_seq }` | DM history with a member (paged). |
| 7 | `CreateChannel { name }` | Create a public channel. |
| 8 | `PostFile { channel, name, mime, data }` | Inline upload (≤ `MAX_INLINE_FILE_BYTES`) posted to a channel. |
| 9 | `SendFileDm { to, name, mime, data }` | Inline upload sent as a DM. |
| 10 | `DownloadFile { hash }` | Whole-blob download (`FileData`). Clients use it for inline-sized files. |
| 11 | `CreateChannelOfKind { name, kind, members }` | Create a channel of a given `ChannelKind`; `members` seeds a private one. |
| 12 | `DeleteChannel { channel }` | Delete a channel and its history (admins). |
| 13 | `SetChannelAccess { channel, kind, members }` | Change a channel's kind or private membership (admins). |
| 14 | `SetRole { member, role }` | Change a member's role, strictly below the caller's own. |
| 15 | `ListFiles` | Every file the caller may see (`Files`; the Drive panel). |
| 16 | `DeleteFile { hash, channel }` | Remove one share of a file (needs `delete` on it). |
| 17 | `FetchAuditLog { limit }` | Governance log, newest first (admins; `limit` clamped to 1–1000). |
| 18 | `FetchQuota` | The caller's storage use and allowance (`Quota`). |
| 19 | `StartUpload { name, mime, size, target }` | Begin a chunked upload (see [Files](#files)). |
| 20 | `UploadChunk { upload, data }` | One chunk of an upload, in order, ≤ `PARTY_CHUNK_BYTES`. |
| 21 | `FinishUpload { upload }` | Commit an upload and post the file message. |
| 22 | `CancelUpload { upload }` | Abandon an upload and discard its spool. |
| 23 | `DownloadChunk { hash, offset }` | One chunk of a stored file (`FileChunk`). |
| 24 | `ShareFile { hash, from, target }` | Re-post a file already shared at `from`, without re-uploading it. |
| 25 | `SetFilePermissions { hash, location, member, perms }` | Change what one share grants: the default (`member: None`) or one member's grant. |
| 26 | `ListFilesPage { offset }` | The file listing from `offset` on. Sent only after a `Files` reply came back holding exactly `MAX_FILE_LISTING` (2,000) entries — an older server never truncates and cannot decode it. |

`target` is an `UploadTarget`: `Channel(channel_id)` or `Dm(member_id)`.

### Responses

Every `PartyResponse` variant, in wire order:

| # | Variant | Meaning |
|---|---------|---------|
| 0 | `Joined { member_id, server_name, tier }` | Join accepted. |
| 1 | `JoinRejected { reason }` | Join refused (bad password, username taken, too many attempts). |
| 2 | `Members(Vec<MemberInfo>)` | Directory, with each member's `role` and online state. |
| 3 | `Channels(Vec<ChannelInfo>)` | The caller's own view of the channel list. |
| 4 | `MessagePosted { channel, seq }` | A post, DM, file or share was stored at `seq`. |
| 5 | `Message(Envelope)` | One message: a live broadcast, or the echo of your own. |
| 6 | `History(Vec<Envelope>)` | One page of channel or DM history. |
| 7 | `FileData { hash, data }` | A whole blob (reply to `DownloadFile`). |
| 8 | `Error(String)` | Non-fatal error not tied to a pending send. |
| 9 | `ActionFailed { channel, reason }` | A send (post, DM, upload, share) was refused. |
| 10 | `Files(Vec<FileEntry>)` | Reply to `ListFiles`; each entry carries the caller's `FilePermissions`. |
| 11 | `Quota(QuotaInfo)` | Reply to `FetchQuota`. |
| 12 | `AuditLog(Vec<AuditEntry>)` | Reply to `FetchAuditLog`. |
| 13 | `Ok(String)` | A governance action succeeded, with a message worth showing. |
| 14 | `DirectoryChanged` | Re-request `ListChannels`. |
| 15 | `UploadReady { upload, chunk_size }` | A chunked upload was accepted; stream it. |
| 16 | `FileChunk { hash, offset, total, data }` | One chunk of a download. |
| 17 | `FilesPage { files, offset, next }` | Reply to `ListFilesPage` only (an older client cannot decode it). `next` is the offset to continue from, `None` at the end. Each page is bounded by 2,000 entries and 4 MiB. |

- **`ActionFailed`** exists separately from `Error` because the client appends
  outgoing messages optimistically and has to know a refusal belongs to the
  message still on screen, so it can take it back rather than leave the user
  believing it was delivered. Correlated FIFO against the client's pending-send
  queue.
- **`DirectoryChanged`** is a nudge to re-request `ListChannels`, not the list
  itself. The list is per member and the hub fans one identical frame out to
  every connection, so broadcasting it would either leak private channels or
  hide them from their own members.

### History paging

`FetchHistory` / `FetchDmHistory` return one page: at most `MAX_HISTORY_BATCH`
(200) envelopes **and** at most `HISTORY_PAGE_BYTES` (4 MiB) of them encoded,
always at least one when any remain (`take_history_page`). The client asks again
with the last `seq` it received whenever `history_page_may_continue` says the
page was cut short — by count, or by size (more than half the byte budget). A
whole channel in one frame stopped fitting past `MAX_PACKET_SIZE` once history
grew, and a count-only page did not fix it: 200 × 64 KiB of text is 12.8 MiB.
The client **merges** pages by server-assigned sequence rather than replacing.

`since_seq = u64::MAX` (`NEWEST_PAGE`) asks for the thread's **last** page
instead (`take_newest_history_page`, same limits, still in ascending order). A
client opens every thread this way and fetches earlier pages when the reader
asks for them. A server that predates it answers with an empty page, since
nothing follows that sequence; the client then pages forward from what it
already holds. An honest thread never reaches that sequence number.

Every other one-frame reply is bounded too: the directory (`MAX_MEMBERS`),
private-channel member lists (`MAX_PRIVATE_CHANNEL_MEMBERS`) and `Files`
(newest `MAX_FILE_LISTING` entries within `FILE_LISTING_BYTES`); file names and
MIME types are reduced on arrival. A reply that still exceeds the frame is
answered with `Error`, and an oversized broadcast is dropped, rather than
ending the connection.

Writes (posts, DMs, uploads, shares, governance) are rate-limited per member; a
refused send is answered with `ActionFailed`, a refused governance request with
`Error`.

### Files

Blobs are content-addressed by SHA-256 (lowercase hex), deduplicated, and
reference-counted per share. `DeleteFile` drops one reference and reclaims the
bytes when the last one goes. It **leaves the message in history**, because
sequence numbers are the identity clients merge on, and removing an envelope
would renumber the channel for everyone who already had it. Clients verify
downloaded bytes against the requested hash; the hash *is* the integrity check.

Limits: `MAX_INLINE_FILE_BYTES` (4 MiB) for an inline upload, `PARTY_CHUNK_BYTES`
(256 KiB) per chunk, and `MAX_PARTY_FILE_BYTES` (100 MiB) for any one file,
inline or chunked. Storage is capped server-wide (1 GiB) and per member
(128 MiB, admins exempt). Both caps count *distinct* content, so a file shared
in three places costs its size once. Both clients choose inline or chunked by
size.

#### Inline upload

`PostFile` / `SendFileDm` carry the bytes in the request. The server answers
`MessagePosted` (and broadcasts the `Message`) or `ActionFailed`.

#### Chunked upload

1. **`StartUpload { name, mime, size, target }`.** The size is declared up
   front, so the server can refuse **before any bytes move**. It refuses when the
   caller is not a member, has a read-only role, may not post to the target
   channel, or names an unknown DM recipient; when the file is empty, over
   `MAX_PARTY_FILE_BYTES`, or over the member's storage allowance; and when the
   member already has `MAX_CONCURRENT_UPLOADS` (4) uploads in flight. That count
   comes from the server's own spools, not from what the connection believes it
   has open. A refusal is `ActionFailed`.
2. **`UploadReady { upload, chunk_size }`.** The upload id is **minted by the
   server** (a random UUID) and bound to the uploader. Another member who names
   it gets "no such upload".
3. **`UploadChunk { upload, data }`**, in order, each ≤ `PARTY_CHUNK_BYTES`.
   A successful chunk gets no reply. A chunk that is too large, or that would
   take the upload past its declared size, cancels the upload on both sides and
   is answered with `Error`. The server accumulates the content hash as chunks
   arrive, so when the upload finishes it already knows whether it holds this
   content.
4. **`FinishUpload { upload }`.** Under the state lock, the server checks that
   the assembled length equals the declared size (an incomplete upload is
   discarded), checks that the member may still post to the target, and
   reserves the storage (no reservation for content it already holds). It then
   writes and fsyncs the blob with the lock released, re-checks the permission,
   and commits. The reply is `MessagePosted` plus the broadcast, or
   `ActionFailed`.
5. **`CancelUpload { upload }`** discards the spool. A disconnect does the same
   for every upload that connection had open, and releases their storage
   reservations.

#### Downloads

`DownloadFile { hash }` returns the whole blob as `FileData`. Clients use it
for files up to `MAX_INLINE_FILE_BYTES`. Larger files are fetched with
`DownloadChunk { hash, offset }`, answered by `FileChunk { hash, offset, total,
data }` carrying up to `PARTY_CHUNK_BYTES` from `offset`. `total` tells the
client when to stop, and a short final chunk is normal. The client reassembles
the chunks in order and checks the result against `hash`. Both forms are
access-checked under the state lock before any byte is read: a member without
`download` gets `UNKNOWN_FILE_ERROR`. The read itself happens after the lock is
released, so a revocation takes effect at the next request.

### Per-file permissions

Every share (a `file_refs` row) carries `FilePermissions { view, download,
delete, share }`. The four rights are separate: seeing that a file exists is not
being able to fetch it, and neither implies being allowed to put it somewhere
else. Grants are normalised so they stay coherent (`download` implies `view`,
and `share` implies `download`). A new share's default grant is view + download.

A member's effective rights on one share resolve in this order:

1. An **admin** holds everything.
2. Anyone who cannot **reach the location** (read the channel, or be in the DM
   thread) holds nothing. That includes the uploader, so making a channel
   private does not leave its files reachable by the people just excluded from
   it.
3. The **uploader** holds everything.
4. Otherwise an explicit **per-member grant** overrides the share's **default**.
5. A **guest** never holds `delete` or `share`, whatever was granted.

`SetFilePermissions` is accepted only from the uploader or an admin, and only
for rights the caller's own effective rights cover: you cannot delegate what you
do not hold. `ShareFile` needs `share` on the named source share. Because content
is addressed by hash, a re-share costs a new reference rather than a transfer.
The new share starts at the default grant: you pass on the file, not your
authority over it.

### Compatibility

The Party protocol is append-only: new variants go on the end of each enum,
because bincode encodes a variant's index. Even so, **community clients and
servers must ship together** across the release that added the per-frame
sequence number and `MemberInfo::role` / `ChannelInfo::members` — an older
client against a newer server drops the connection at the first frame. Anyone
self-hosting a community server has to restart it on the matching version.

## Compatibility Notes

- history/storage migrations are separate from wire compatibility
- v1 invite support remains for backward compatibility
- protocol docs must be updated whenever message encoding, handshake ordering, or trust semantics change
