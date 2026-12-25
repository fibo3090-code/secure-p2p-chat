# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
(`Added` / `Changed` / `Fixed` / `Security` / `Removed`, plus `Performance`,
`Documentation`, and `Dependencies` where they earn their keep), and the
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Versions with a published tag link to a GitHub comparison; earlier versions
predate tagged releases.

## [Unreleased]

> **Hosts that use a connection password: update them first.** The password proof
> changed (protocol v6), and an updated client refuses to answer a host on 1.18 or
> older that asks for one. Connections without a password are unaffected.
>
> **Versions 1.16 and older can no longer connect**, to a person or to a
> community. Everyone needs 1.17 or later.
>
> **Going back to an older version:** once a conversation has more than about
> 60 messages, your history is stored in a new format that 1.18 and older
> refuse to open. They say so and change nothing. If you then let the older
> version start a new history and come back here, the previous one is kept and
> the app says where.

### Performance

- **Typing no longer slows down with many conversations.** The list is not
  redrawn at each key press, and dates are formatted with shared formatters.
- **Long conversations open quickly.** The app loads the last 300 messages and
  fetches earlier ones when you ask for them, instead of sending the whole
  conversation to the screen at every update.
- Image previews appear one by one as they load, newest first, reduced to the
  size shown, within a fixed memory budget.
- **Receiving a large file no longer fills the memory.** Data goes straight to
  disk, and a receiver that cannot keep up now slows the sender down.
- **Communities open on their latest messages.** They used to load every channel
  from its first message at each launch. **Show earlier messages** fetches the
  rest. Works with older community servers, without the speed-up.
- **Saving writes only what changed** instead of the whole history. Messages of
  longer conversations move to encrypted files in `history.json.enc.d`, beside
  `history.json.enc`; keep the two together if you copy your data by hand.

### Added

- Ending a conversation is now told apart from losing it. Hanging up,
  **Disconnect** and quitting the app send an authenticated goodbye inside the
  encrypted session (`Bye`, tag 15), so the other side says "Bob
  disconnected"; a session that ends without one (a crash, a dropped network,
  an older version) says "Connection to Bob lost".
- A connection that is lost comes back on its own. The app dials the contact,
  the address or the relay code again, less and less often for about an hour,
  into the same conversation; the conversation says so meanwhile.
  **Disconnect**, blocking or deleting stops it.
- A name a peer chose for themselves is marked as such ("Name chosen by them")
  until a saved contact confirms it.

- Communities can be moderated. Admins can remove a member, ban one (and lift the
  ban), and delete messages from lower roles in a channel; everyone can delete
  their own messages. A deleted message leaves "Message deleted" in its place and
  takes the file it shared with it. An older app shows `[message deleted]` for new
  deletions, and needs a restart to see those of messages already on its screen.

- **Hide my IP address behind relays** (Settings; `:set hide-ip on` in the terminal
  client): everything goes through the relay, so the other person never sees your
  address. The Relays page used to suggest this was always the case; it now says
  that a relay connects you directly when it can.

### Changed

- A dead connection is noticed after about a minute instead of five
  (`Presence`, tag 16), also in the middle of a file. Older versions keep the
  five minutes. Community connections are watched too.
- "Delivered" now means saved on the other person's disk, not only received.
- A file says "Not sent" when its sending was cut short and "Sent — no
  confirmation" when the connection ended before a receipt.
- File sizes follow the interface language (Ko, Mo, Go in French).
- A key accepted automatically (the auto-trust setting), without anyone
  comparing the safety code, no longer shows as **Verified**: the conversation
  says "Not compared", a contact saved from it starts **Unverified**, and it
  no longer vouches for the same key in another conversation.

- Deleting a community channel or a shared file asks in a dialog that says what
  is lost, instead of a second click on the same button.
- Community conversations read like the others: day separators, clickable
  links, and the time beside the text.
- Choosing a connection password shorter than 12 characters shows a warning. It is
  still accepted.
- Every sentence the core sends to the desktop app (errors, warnings, community
  notices, the activity log) is now translated, and file sizes follow the
  language ("1,5 Mo"). CI fails when a new one has no translation.

### Security

- A community refuses a username or channel name that can be mistaken for an
  existing one (`аdmin` with a Cyrillic letter, `Élodie` and `élodie`).
- A member can no longer push entries out of a community's activity log by sharing
  and deleting their own files, and the stored log is limited in size.
- A community server can no longer keep the app loading the same messages for ever.
- A role change the community server could not save no longer stays in force until
  it restarts, and an ownership token is not spent on a claim it could not save.
- Being refused by a community for another reason than its password no longer makes
  the app forget that password.
- Connections with versions 1.16 and older are refused, with a message saying the
  other side must be updated. Someone on the network could pretend the other side
  was one, and then make both safety codes match.
- The proof of a connection password is slow to guess from (Argon2id).
- Identity proofs sign the whole key exchange, so altering its negotiation on the
  path breaks the connection.
- Files saved from a community are marked as downloaded on Windows, like files
  received in a conversation, so SmartScreen and Protected View apply to them.
- A key accepted by the auto-trust setting no longer becomes **Verified** by
  blocking and unblocking the contact or importing their signed link.
- A caller can no longer make its verification prompt disappear, or take over a
  connected conversation, by choosing the conversation id it offers.
- The relay caps connections in total and per address, and refuses oversized or
  padded control messages; handshake packets are capped at 16 KiB.
- Community server: checking who may see a private file no longer costs a hash per
  member, and directory listings have a per-member budget.
- The app window can no longer be sent to a web page (by a middle click on a
  link in a message, say), nor open another window, and the page inside it may
  use only the two system features it needs.
- Remembered community passwords are sealed under a key derived for that
  purpose alone (HKDF-SHA256 from the history key) instead of the history key
  itself. Existing entries are resealed at the next launch; nothing has to be
  typed again.

### Fixed

- Messages could be lost. One in flight when the app closed or crashed, or
  sent to a new contact who had not answered yet, read "Sent" for ever and was
  never sent again; one received just before a crash was lost although its
  sender saw "Delivered"; community posts in flight when the connection dropped
  vanished from the screen. All of them are now sent again, and a repeat is
  recognised and not shown twice.
- A file received in full but not accepted yet was deleted at the next launch.
- "Delivered" could be sent for a message that a simultaneous save had just
  removed from the disk.
- Hosting through a relay that does not answer says so within seconds, instead of
  looking like it is waiting for your contact for ever.
- After a lost connection, waiting at the relay for that person stops after an
  hour, and nobody else holding the code gets a safety-code prompt from it.
- A peer who came back before their lost connection was noticed opened a second
  conversation. There is one now, also when both people connect at once, and
  duplicates left by earlier versions are joined without losing a message.
- The owner of a community was refused with "incorrect server password" after
  every restart. The server now recognises its owner by their key.
- Blocking someone while sending them a file left the transfer running for ever
  and refused every later one.
- A relay code stopped working after five minutes of waiting, with nothing said;
  an unknown code was reported as a firewall problem; and a failed relay
  connection left an empty conversation behind.
- The macOS app is now signed as a whole (ad hoc). Only its binary was, which
  makes a Mac with Apple silicon report a downloaded copy as "damaged" with no
  way to open it. macOS still asks you to approve the app once, because it is
  not notarized. The README, user guide and release page now explain that prompt
  and the Windows one.
- **Larger text sizes no longer push the message box out of the window.** Panes
  also switch to their narrow layout at the size where they really run out of
  room, and the first-run screen scrolls in a small window.
- Switching conversations no longer throws away an unsent message: each one
  keeps its own draft until the app closes (it is never written to disk).
- Warnings, including the security ones, looked like ordinary information and
  vanished in four seconds. They now look like warnings and stay twelve.
- Conversation info no longer says "Verified, you compared safety codes" about
  a key that was accepted automatically.
- In Communities, the button for a channel of a specific kind was outside its
  column, and the "operator can read messages" badge was covered in French.
- Keyboard and screen readers: focus returns to the button after Escape and
  moves to what replaces a form, errors are announced, form fields have real
  labels, and badge contrast meets WCAG AA in the light themes.
- Opening **Shared files** right after the Communities page appears no longer
  jumps back to the conversation.
- The desktop app now says when your messages are no longer being saved (a full
  disk, a read-only folder). It used to carry on without a word and lose
  everything since the last good save at the next restart. The notice stays
  until saving works again, and the first attempt to close the window is held
  back so nothing is lost by surprise.
- A community server that cannot write a change to its database (a role, a
  channel's access, a deletion, a shared file) refuses and undoes it, instead
  of confirming something the next restart would reverse.
- Leaving a community, or remembering one, is no longer reported as done when
  the list could not be written.
- The terminal client says when removing a contact also unblocks them.
- The terminal client no longer says "Fingerprint accepted" for a connection
  that had already ended, or "History cleared" when the saved file is still
  there.
- A safety-code warning about a changed key now names the conversation it is
  about. A conversation used to be renamed to whichever saved contact held the
  presented key *before* the key check, so Alice's conversation could warn
  "Bob's safety code changed" and stay renamed after you rejected the key. A
  conversation now takes a contact's name only once its key is accepted with
  no warning against it.
- After you accept a new person's safety code, the conversation says it is
  waiting for them to check yours, until they do. It used to look verified on
  both sides while they were still at their prompt.
- Turning **Accept new peers** back on when the port has been taken meanwhile
  now says what happened (the door is open, listening failed), shows the
  switch as on, and tries the port again next time. Before, it reported the
  unlock as failed and never listened on that port again.
- **Refuse and block** on a caller who already hung up now blocks them
  without an error.
- Saved communities: one that cannot be reached at launch is listed (and can
  be left) instead of being retried invisibly until restart; one whose server
  key changed shows the security warning instead of never appearing; a
  reconnect that drops before the server answers keeps retrying, and
  **Rejoin** no longer asks for a password it still has; a password mistyped
  in a manual join no longer erases the saved one; a remembered password that
  happens to be 32 hex characters is no longer forgotten after each join.
- A community saved before 1.18 as a bare address (no port) still reaches a
  server that stayed on the old default port 12345.
- Windows: password fields no longer show two "eye" buttons.

## [1.18.0] - 2026-12-08

> **Hosts that use a connection password: update them first.** The client now
> proves it knows the password instead of sending it (protocol v5). An updated
> client refuses to answer a host on 1.17 or older that asks for a password,
> and says to update it. Older clients can still connect to an updated host,
> and connections without a password are unaffected.
>
> **Community server operators: the default port is now 12346** (it was
> 12345, the app's own port). A server started without `--port` moves when
> upgraded; pass `--port 12345` to keep members' saved addresses working.
>
> The **Forest** and **Rosé** themes are gone; anyone using one is moved to
> **Midnight**. Building from source now needs Rust 1.92.

### Added

- Six new themes in Settings → Appearance: **Fjord**, **Abyss** and **Mocha**
  (dark), **Paper**, **Lilac** and **Mint** (light). Every theme now shares one
  finish (same type, same depth and glow recipe) and only changes colours, and
  the logo takes each theme's own colours. The **Forest** and **Rosé** themes
  are withdrawn; anyone using one is moved to **Midnight**.
- A conversation you started by typing someone's address now offers
  **Reconnect** once they go offline: the app remembers the address you dialled
  and calls it again into the same conversation. Before, it could only offer to
  copy your invite link. The peer's key is still checked on every reconnect.
- **Write to a contact who is offline.** The desktop app keeps the message box
  for a verified contact who has gone offline. What you write is saved in the
  conversation as **waiting** and sent, in order, as soon as they reconnect and
  present the key you verified. If their key has changed in the meantime, the
  waiting messages are held until you choose to send or delete them. Files are
  not queued, and a conversation that was never verified still cannot be
  written to offline.
- **The desktop app is available in French.** Choose the language in Settings
  → Appearance, or on the unlock screen; the default follows the system
  language.
- **Your contacts see your name.** The name you picked travels to the person
  you connect with once you have both accepted the safety code, and their
  conversation shows it instead of an address or "Peer 8de3…". Renaming
  yourself updates it on their side straight away. A name you gave the
  conversation, or a saved contact's name, still wins. Someone on 1.17.0 or
  older connects as before and keeps their old label (new `Profile` frame,
  ignored by older versions; no protocol version change).

### Changed

- The community server (`messenger-server`) now listens on **12346** by
  default, and the app dials 12346 when a community address has no port. It
  used 12345, the app's own port, so the two could not run on one machine. A
  server that relied on the default moves to 12346 when upgraded: start it
  with `--port 12345` to keep members' saved addresses working.

- `curve25519-dalek` 5.0.0 → 5.1.0 for RUSTSEC-2026-0620 (wrong results from
  the AVX-512 backend on attacker-chosen points). This app never enabled that
  backend, so shipped builds were not affected; the update clears the
  advisory.

- The Linux `.deb` and `.rpm` packages recommend `xdg-desktop-portal-gtk` or
  `zenity`. Without either, "Send file" and other file pickers did nothing at
  all on a minimal desktop.

- The community server and the relay server shut down cleanly on Ctrl+C or
  SIGTERM (what `docker stop` and systemd send), logging that a stop was
  requested, instead of being killed mid-write.

- **Desktop app redesign.** The shell, conversation list and thread, every
  full-width page and the main dialogs were reworked against today's best chat
  apps:
  - The app carries its real logo (the bubble from the app icon), and its accent
    is taken from it: a blue-indigo with white ink.
  - The design-system typefaces (IBM Plex Sans, Space Grotesk, IBM Plex Mono)
    are bundled locally. Nothing is fetched from a third party.
  - Sent messages are filled bubbles, grouped by turn, with the time and
    delivery ticks inside.
  - File cards are one line, and a received program (`.exe`, `.lnk`, …) is
    labelled as one before anyone clicks it.
  - The app-wide title bar is gone. Accepting new peers is a labelled switch in
    the sidebar, and the theme lives in Settings.
  - Trust is said in words ("Verified" / "Not verified"), with an encryption note
    at the top of every direct conversation and a verdict in Conversation info.
  - The verification dialog shows the safety code laid out for reading aloud and
    the route (direct or relay). It warns, with trusting made deliberate, when a
    contact you verified presents a different key.
  - Offline conversations end in one action: Reconnect, or Copy invite link when
    there is no saved address. A listening conversation shows the addresses to
    share, an invite link and Stop listening.
  - Contacts, Relays, Communities and Settings share one page template (Settings
    has a section index). New connection keeps its Direct / Via relay choice
    under Dial and Host, with the action in a footer.
  - Daylight was redesigned, and every text colour holds at least 4.5:1 in all
    five themes.
- **Desktop app, second pass after an independent review.**
  - **Reachability:** listening is no longer shown as a conversation. A single
    status under the Chats title shows whether you are listening and whether new
    peers are accepted. It opens a panel with the addresses to share, your invite
    link, an "Accept new peers" switch and Start/Stop listening.
  - **Trust:**
    - Conversation info puts your fingerprint beside theirs, so a later check is
      a real comparison.
    - Accepting a changed key reads "trust new key".
    - Relay copy now says what a relay *can* see (both IP addresses and when you
      talk), as well as what it can't.
    - A community's server key has a colour grid, a Copy button and a "pinned"
      marker.
  - **Accessibility:**
    - The conversation is announced as it arrives, with who wrote each message.
      Reading history is no longer interrupted: a "New messages" pill appears
      instead.
    - Arrow keys work in the conversation list and in menus.
    - Ctrl +/− zoom works, and there is a Text size setting.
    - Focus is visible inside sent bubbles, and controls in Daylight have
      clearer edges.
    - Password fields have real labels.
  - **Look:**
    - Sent bubbles carry a hint of the logo's teal.
    - The list rows and the header show fewer badges.
    - The date separator is quieter.
    - Settings is centred like the other pages.
  - **Offline:** a failed Reconnect says why and what the other person needs to
    do.


- The test suite was audited and restructured: the client's 21 integration
  test binaries are one, with one shared harness; tests that could not fail
  (Mutex and `HashMap` round-trips, assertion-free checks, negative checks
  that only waited) were removed or rewritten against a barrier; the key
  schedule is pinned by known answers; TUI tests no longer touch the real
  data directory; a flaky test now fails CI. The Rust suite runs in about 30 s
  instead of 44 s with the desktop bridge included.

- Desktop: the dropdowns (notification content, community roles) follow the
  theme instead of opening as a white system list, and the "What
  notifications show" row in Settings lines up like the others.

### Security

- A peer whose identity key is weaker than 2048-bit RSA is refused, and
  Ed25519 signatures are checked strictly (a weak key could otherwise make one
  signature valid for any message).

- An old-style (unsigned) invite link can no longer change a contact you
  already have. Anyone can write such a link for a known person, and importing
  one used to replace that contact's name and address.

- Opening a file a contact sent now asks first unless it is a picture, PDF,
  plain text, audio or video. Previously only a fixed list of program types
  asked, and it missed disk images, macro-enabled Office documents, HTML and
  several Windows and macOS launchers, which opened on one click. Received
  files are also marked as downloaded from the Internet (Windows) or
  quarantined (macOS), so the system's own checks apply when they are opened.

- Notifications no longer show the message text by default — only who wrote
  it. Notification text is kept by the operating system and can appear on the
  lock screen, outside the app's encryption. Settings → "What notifications
  show" (or `:set notification-content` in the terminal) offers full text or
  nothing at all.
- The connection password is no longer sent to the host. The client proves it
  knows the password with a value bound to that one connection, so someone
  posing as the host — before you have compared the safety code — no longer
  learns it. A host on an older version that asks for a password is refused,
  with a message to update it; older clients can still connect to an updated
  host.

- Dialling a contact imported from an invite now checks the key that answers
  against the one the invite named (audit CRYPTO-04). A different key gets a
  warning in the verification prompt itself — "this is not the key in Alice's
  invite" — in both the desktop app and the terminal client, and the
  auto-trust setting no longer applies to it. The invite's key answering is
  still not trusted on its own: it gets the ordinary safety-code prompt. A
  conversation whose key changed now says so in the prompt too, not only in a
  toast.

### Fixed

- The invite link in New connection now includes your public address once
  the router has reported it (up to about 15 seconds after you start
  listening). A link copied before then carried only your local address.
- A message written to someone who then refused the safety code no longer
  reads "sent" forever. On first contact no receipt had been seen from that
  peer yet, so the earlier fix did not apply; a session that ends without a
  word from the peer now puts what it carried back in the queue, and the
  toast says it did not get through.
- A Reconnect that fails no longer leaves the conversation showing
  "Connected": a dial that started and failed between two refreshes was
  invisible to the window. A session still dialling or waiting on a safety
  code now reads "Connecting…".
- Blocking is silent, as promised: a blocked caller is refused with no toast
  (it used to raise "you refused their safety code" and a half-English
  "tried to connect" every time they rang). A blocked conversation says so,
  offers Unblock, and no longer offers to queue messages. Pressing
  Disconnect or refusing a code is no longer echoed back as "X disconnected".
- Listening survives a restart: starting it turns on "Listen automatically
  at startup" with the port actually used (a port picked because 12345 was
  taken used to fall back to 12345), and stopping it turns that off.
- A relay session can be opened while listening directly; each stops on its
  own. After it opens, the dialog offers Done, and it closes itself when the
  other person connects.
- The conversation opens by itself once both safety codes are accepted (or a
  relay session connects), instead of leaving "Select a conversation".
- A sent file reads "Sent — not saved yet" until the receiver
  saves it (they may still have to accept it), instead of a "File sent" toast before they had even accepted it.
- A community owner asked for the password after a server restart is told
  why: the one-time owner token was used up.
- French: "Connexion avec X terminée" and "Vous avez bloqué X" instead of
  "déconnecté(e)" / "bloqué(e)"; a blocked contact no longer reads "Bloqué"
  twice.
- Messages from the app's core (toasts and errors) are translated, and say
  why in plain words: "nobody is listening at that address" instead of
  "Connection refused (os error 111)". Errors now go away after 20 seconds,
  the same message is shown once, and toasts that only repeated what the
  screen already said ("Listening on port…", "Chat deleted") are gone.
- Setting a password now also asks for your name (optional), so contacts no
  longer all see "User".
- The invite tab warns when you are not listening, since the link cannot reach
  you until you are; long links are shown on three lines.
- The safety-code prompt closes the New connection dialog instead of opening
  underneath it. The Host pane shows **Done** once you are listening, and shows
  your address straight away if you already were.
- Communities rejoin on their own after a server restart or a network drop
  (same pinned key), and every saved community is rejoined when the app is
  unlocked, so a password is typed once, not at every launch. It is kept in
  `parties.json` sealed under your identity's history key and bound to that
  community's address and pinned key, and forgotten when the server refuses
  it. **Rejoin** no longer asks for the password again. After a wrong password the screen says
  so once, hides member-only controls, and does not ask to verify the server
  again. The username starts as your own name, and the join form says where
  the owner claim token goes.
- A sent file's card says **Delivered** once it is, not "Sent" beside a double
  tick.
- A port already in use says so and fills in the next one.
- Changing the text size keeps the clicked button on screen.

- **Stop listening** now stops listening. It deleted the "listening" row and the
  app opened the port again a second later; it now really stops, and turning
  **Accept new connections** back on resumes on the same port.
- A conversation menu now has **Disconnect**, **Save to contacts** and
  **Block**, and the safety-code prompt has **Reject and block** and an
  optional name for the person, so an unknown caller no longer stays
  "Peer 1a2b3c4d" forever.
- The safety code reads `31 85 18` again instead of `31 │ -85-18`.
- Messages that arrived while another tab (Contacts, Settings…) was open are no
  longer marked read behind your back.
- Dialling a wrong address no longer leaves an empty conversation behind, and
  the other person quitting no longer shows a red "early eof" error, just
  "… disconnected".
- Messages still unconfirmed when a connection drops are put back in the queue
  and sent again on reconnect, instead of looking delivered.
- Importing the signed invite of someone you already verified links the
  contact to that conversation and gives it their name.

- A desktop host with one peer connected said "2 connected": the listener
  waiting for the next peer was counted as a person. Starting to host also
  showed the same "Listening on port …" notice twice.

- The terminal client no longer greets a fresh install with "History
  unreadable — nothing is being saved". Quitting at the first-run password
  prompt used to save an (empty) history under a key that was never written
  down, so the next launch, with a new identity, could not read it. Nothing is
  saved now until the identity itself is.

- Relay with hole punching on Windows: a failed punch attempt ran about
  1.5 s past its time limit before falling back to the relay, because a
  connection attempt still in flight at the deadline was waited out. It now
  stops at the deadline.

- Community server: a member who started a large upload and then sent
  nothing kept holding the server's upload budget, so a few such uploads
  blocked everyone else's. An upload that sends nothing for two minutes is
  now dropped.

- Desktop: a received `.csv` now asks before it opens, like other types
  that are not known to be display-only — it usually opens in a spreadsheet,
  where a cell can run a command. `.xht`, `.shtml`, `.svgz` and `.sldm` are
  treated as able to run code.
- Community server: a data directory it may write but does not own (a
  root-owned Docker volume, say) no longer stops it from starting after the
  upgrade that made the directory owner-only. It starts and logs a warning
  saying to restrict the directory.

- Hosting: a saved contact who connected to you with a different key — a new
  device, or someone intercepting them — got a fresh conversation and a
  prompt that looked like a stranger's first connection. When the connection
  comes from that contact's address, the prompt now warns that it is not
  their key. Accepting does not change the key saved for them. The desktop
  verification dialog no longer treats "could not look this conversation up"
  as a first meeting, and a contact you marked Trusted stays Trusted when you
  accept their new key. A key change that also contradicts a contact's invite
  now says, before you accept, that the contact will be moved to the new key.

- A file still arriving when the sender started another one used to vanish
  from the transfer list without a word. It still stops — one file at a time
  per sender — but a warning now names the file that was interrupted.

- A community server that cannot write a message to its database (a full
  disk, say) now refuses it, so the sender's app takes it back off the screen.
  It used to confirm the message and lose it at the next restart. A refused file
  or share also leaves nothing behind: it used to stay counted against the
  sender's storage, and the retry was refused as "already shared there".
- The desktop app's diagnostics bundle now contains its recent log (scrubbed
  of addresses and identifiers), and a crash leaves a report in the app's data
  folder. Before, a release build's log went nowhere and the bundle said so.
- The terminal client's message and command boxes scroll with the cursor, and
  the cursor follows wrapped lines; text past the third row used to be hidden.
- The terminal client's fingerprint and confirmation text is readable on a
  light background (it was white), and `NO_COLOR` is honoured.
- The terminal client now says when history cannot be saved to disk (once,
  until a save works again) instead of only logging it, and refuses a
  community upload over the size limit before reading the file.
- `--relay-server` now logs to stderr (filtered by `RUST_LOG`); it printed
  nothing at all, not even that it was listening. A relay token passed on the
  command line is no longer written into the event log.
- Opening the desktop app a second time no longer starts a second copy over
  the same data. The two copies each rewrote the whole message history from
  their own memory, so the one that saved last erased what only the other had
  received. The second copy now says the app is already running and touches
  nothing.
- Unlocking no longer freezes the desktop window while the password is
  checked; the key is derived in the background. Setting or changing the
  password is about twice as fast: the key is derived once instead of twice,
  and the four Argon2 lanes now run in parallel.
- Relay with hole punching: over a slow link one side could end up on the
  direct connection and the other bridged to a closed one, so neither could
  talk. The relay server's verdict now decides for both. A peer can no longer
  point the punch at the host's own loopback or link-local services — also
  when written as an IPv4-mapped IPv6 address such as `[::ffff:127.0.0.1]` —
  and connections to the punch port that say nothing no longer delay it.
- Terminal client: a command given more words than it takes ignored the rest
  silently, so `:connect 10.0.0.5 9000` dialled port 12345. It now says which
  word was unexpected and shows the usage.
- Hosting behind a double or carrier-grade NAT left the router forwarding the
  port to this machine for an hour, although the mapping was rejected as
  unreachable: the router was asked for the forward before its external
  address was checked. It is checked first now, and a network with no NAT-PMP
  gateway is detected in about 3 seconds instead of 15.
- A session dropped with "Decryption failed" when both people sent at once
  — chatting or transferring files in both directions — at a key rotation.
  The host could start a second rotation before the peer had switched to the
  first, discarding the key the peer's in-flight messages used. It now waits.
- Connecting to a contact imported from an invite now checks the key that
  answers against the one the invite named, and warns when they differ instead
  of showing an ordinary first-contact prompt; such a key is never accepted
  silently as some other peer you know.
- A contact whose saved address had gone stale was never reached even when it
  had a relay route; the relay is now tried when no direct address answers.
- A session ended if the two people compared the safety code more than five
  minutes apart: the side that accepted first timed out waiting for the other.
- The connection password was not asked for when hosting through a relay.
- Relay server: a host that disconnected while waiting kept its token for five
  minutes, so its own reconnect was refused; and a few addresses could fill
  the rendezvous table and lock every other host out.
- Hole punching: a stranger who reached a peer's punch port could echo its
  hello back and take over the connection attempt, so the punch and the relay
  fallback both failed. The hello tag is now bound to each side's role;
  peers on the older version are bridged through the relay instead.
- A damaged `identity.json` (a nonce of the wrong length) crashed the unlock
  instead of reporting an unreadable identity.
- Desktop: `set_password` on an unlocked app re-protected the identity under
  any new password without asking for the current one; it is now first-setup
  only. A second unlock (a double-submitted form) reloaded the history over
  messages not yet saved, dropping them.
- Desktop, Communities: text typed in a direct message stayed in the box after
  switching to a channel, and Enter posted it there — drafts are now per
  conversation. A slow history response could show one channel's messages
  under another's name. Read marks were lost on every restart, so the whole
  history came back badged.
- Desktop: a link whose text hid a right-to-left override displayed as a
  different address from the one it opened; links now end at any invisible
  formatting character, and names and message text are bidi-isolated. Text
  dialogs open with the field focused again, and return focus to what opened
  them.

### Dependencies

- `rsa` 0.9 → 0.10. Its private-key arithmetic is now constant-time
  (`crypto-bigint`), which fixes the Marvin timing advisory RUSTSEC-2023-0071
  that `deny.toml` had accepted (the app only ever signed with RSA, never
  decrypted). Keys, fingerprints, the derived Ed25519 subkey, the history key
  and RSA-PSS signatures are byte-for-byte what 0.9 produced, pinned by a new
  known-answer test, so existing identities, histories, pins and peers on older
  versions are unaffected in both directions.
- UPnP port mapping (`igd-next`) 0.17 → 0.18. `mdns-sd`, `uuid`, `serde_json`,
  `arboard`, `open`, `log`, `unicode-width`, `tauri-build`, `tauri-plugin-log`
  and `proptest` move to their latest compatible releases.
- Native file dialogs: `rfd` 0.17 → 0.18 (GTK3 memory-leak fixes among
  others). It needs Rust 1.92, so the minimum supported Rust version for
  building from source rises from 1.90 to 1.92.
- `rusqlite` 0.43 → 0.44 (community server database) and `mdns-sd` 0.22 → 0.23
  (nearby devices).
- Desktop front-end: lucide-react 1.96, and the Tauri CLI moves to 2.12 to
  match the Tauri crate and `@tauri-apps/api`.
- Development tooling only, nothing that ships: jsdom 30, Playwright 1.66,
  `@vitejs/plugin-react` 6.4, Vitest 5.1. The Vitest, `undici`,
  `brace-expansion` and `zod` updates clear five advisories in the test and
  build tooling; `npm audit` now reports none, with or without dev
  dependencies.
- Desktop notifications on Linux (`notify-rust` 4.19) now talk to D-Bus through
  `zbus` 6, which retires three unmaintained-crate advisory acceptances.
  `uuid`, `zeroize` and `tauri-plugin-log` move to their latest patch releases.
- `url` 2.5.9 and `cookie` 0.18.3 fix RUSTSEC-2026-0592 (stack overflow on
  nested `blob:` URLs) and RUSTSEC-2026-0594 (private-cookie nonce reuse after
  `fork`), reached through Tauri (and, for `url`, the UPnP client). `chrono` is now flagged unmaintained
  upstream (RUSTSEC-2026-0543) with no release to move to; it is accepted, with
  the reason, in `deny.toml` and `SECURITY.md`.

## [1.17.0] - 2026-11-09

> **Community server operators: a restart on this version needs a flag.** The
> server now refuses to start without `--password` (or `PARTY_PASSWORD`) unless
> `--open` is passed explicitly, and the first member to join no longer becomes
> the owner. On startup an unowned community prints a one-time owner claim
> token; join with it in the password field, or start the server with
> `--owner <fingerprint>`. Existing owners keep their role.
>
> **Upgrade everyone you verify safety codes with.** Protocol v4 makes the
> six-digit + emoji code sound against a man in the middle. A v3 (1.16.x) peer
> still connects, but the app warns that its code is a weak check — compare the
> full fingerprint with them instead until they update.
>
> The Communities wire format is compatible both ways: clients and servers on
> 1.16.x and 1.17.0 can be mixed.

### Security

- **The community server's bundled SQLite is updated to 3.54.1**
  (`rusqlite` 0.41 / `libsqlite3-sys` 0.39.1) for RUSTSEC-2026-0459
  (CVE-2026-119375): SQLite before 3.54.0 could return uninitialized memory
  when opening a database whose `-wal` file has a different page size. Only the
  server links SQLite, and only a `party.db` someone else could write was
  exposed.

- **Community servers can now limit how long they keep history.**
  `--retain-days <DAYS>` deletes messages and shared files older than that, at
  startup and hourly (each channel and DM keeps its newest message, so
  numbering never restarts). Without it, history is still kept indefinitely.
- **A community's full file list is reachable again.** The listing was capped
  to fit one frame; a client now pages through the rest. Older servers and
  clients are unaffected.

- **Community screens now say that the server's operator can read them.**
  Channel messages, community DMs and shared files are stored on the server
  unencrypted; the app said so only on the join screen. Every community view
  now carries an "Operator can read messages" badge, community DMs carry a
  note, and the README no longer claims every conversation is end-to-end
  encrypted.
- **"Delete Everything" now exists.** The guide described it, but nothing
  implemented it. Settings → Delete all data (password plus typing `DELETE`)
  and the terminal client's `:wipe` remove the identity, history, saved
  communities and diagnostics, then quit; nothing written afterwards can put a
  history file back. Only files the app wrote are removed, and the folder only
  if that empties it. The guide now lists where each app keeps its data and
  says plainly that uninstalling removes nothing.

- **The safety code could be forged by a man in the middle.** The six digits
  and three emoji were derived from both sides' temporary keys with nothing
  stopping an attacker from choosing its key after seeing the victim's, so it
  could try keys until both victims saw the same code (well under a second for
  the digits alone). Protocol v4 makes the connecting side commit to its key
  before seeing the other's. Older (v3) peers still connect, but the app now
  warns that their safety code is a weak check and the fingerprint should be
  compared instead.

- **One idle connection could make a host unreachable.** The listener accepted
  a single connection and closed the port while that connection's handshake
  ran, so a connection that sent nothing kept everyone else out for 15 seconds
  at a time, indefinitely. The host now keeps listening while up to four
  handshakes run, each with one overall 20-second deadline, and applies the
  per-address rate limit before a connection takes a slot. A wrong connection
  password no longer ends hosting; it is reported and the host keeps
  listening.

- **A frame you sent could be echoed back and accepted as your peer's.** Both
  directions of a session share one key, so anyone on the path (a bridging
  relay, hostile Wi-Fi) could reflect your own "yes" back to you as the
  peer's reply, mark your messages delivered with your own receipts, or end
  the session with your own key rotation. Each side now refuses frames that
  carry its own direction bit, on direct sessions and community connections
  alike. Wire-compatible with existing peers.
- **A client could force the host to rotate keys.** Only the host rotates the
  session key; a `Rekey` from the client is now ignored.

- **Whoever joined a new community first became its permanent owner** — and
  servers were open by default, listening on every interface. Anyone who
  reached the address before the operator (a scanner, anyone the address
  leaked to) owned the community: appointed its admins, read its private
  channels and audit log, and could not be removed without editing the
  database. Being first now grants nothing. Until a community has an owner the
  server prints a one-time owner claim token; the operator joins with it in the
  password field. Alternatively `--owner <fingerprint>` names the owner
  outright, and also moves ownership back from whoever holds it. A community
  that predates roles is no longer handed to a random member either. The
  server now refuses to start without a password unless `--open` is passed
  explicitly.
- **One community member could make a community permanently unjoinable.**
  History pages were capped at 200 messages but not by size, so about 130
  long posts made every page that covered them too large to send — and a
  reply the server cannot send ends the connection. Every client fetches
  history on join, so everyone was disconnected on joining, and the history
  was durable, so it survived restarts. A file's MIME type was also stored
  exactly as sent, so a single upload could do the same to the live broadcast,
  disconnecting every online member at once. Pages are now limited by size as
  well as count (and the apps keep paging when a page was trimmed), file
  names and types are bounded when a file arrives (and repaired on load in
  existing databases), the member directory, private-channel lists and file
  listing are capped to fit, and a reply that still does not fit becomes an
  error instead of a disconnect.
- **One community member can no longer flood everyone else.** Only channel
  creation was rate-limited; any member could post maximum-size messages and
  DMs, re-share files or change permissions as fast as their connection
  allowed, each one written to disk while every other member waited. Each
  member now has a budget for writes and for message text (generous for a
  person, tight for a script); a message over it is refused and taken back
  off the sender's screen with a "sending too fast" notice.
- **Anyone who could reach a community server could exhaust it without
  joining.** Connections had no time limits and there was no cap on how many
  could be open: a socket that finished the handshake and never joined was
  held forever, so one address within the reconnect limit could use up the
  server's file descriptors in under an hour, after which nobody could join.
  Unjoined connections are now closed after 30 seconds, the handshake and
  every write have deadlines, idle-but-dead connections are detected with TCP
  keepalive, and the server caps connections overall (512) and per address
  (32).

- **A peer could impersonate any contact whose public key it knew.** A
  public key was fingerprinted from the first key block found in its text,
  while signatures were checked against the key the PEM parser returned, and
  a key could carry a second block in front of the real one. A peer — or an
  on-path relay — could therefore present a trusted contact's fingerprint
  while signing with its own key, and be accepted with no safety-code prompt;
  the same trick could take over a community member's (or the owner's) seat,
  or make a "signed" invite redirect a verified contact. Fingerprints are now
  computed from the parsed key, and a public key with anything but exactly one
  key block is refused. Fingerprints of genuine keys are unchanged.
- **A crafted unsigned invite link could crash the app** when pasted. Same
  cause, same fix.

- **Blocking a contact now holds even if their invite spelled the fingerprint
  in capitals.** The invite's fingerprint check ignored case, but the contact
  kept the fingerprint as written, and the block compared it exactly against
  the lowercase one a connection presents — so the block matched nothing.
  Fingerprints are now stored in one canonical form (on import, on manual add,
  and on load for existing contacts), and the block check ignores case too.
- **The community server's private key is no longer briefly world-readable.**
  It was written and then restricted to the owner, which left it readable by
  any local user in between; it is now created owner-only and written
  atomically, so a crash can no longer leave a truncated key either.

- **Community usernames and channel names can no longer hide characters.**
  Invisible and text-direction characters let one name pass for another
  (`ad\u{200B}min` displayed as "admin") or display as nothing at all.
- **An unsigned invite link is no longer reported as signed.** Signed links
  were recognised by searching for `/v2/`, which an unsigned link's payload can
  contain by chance.
- **A community server can no longer make the app use unbounded memory**, by
  asking for 1-byte upload chunks (one request per byte) or announcing a
  download larger than any server may store.
- **A file arriving from a peer is now sanitised by the receiver as well as by
  the decoder.** Until now only one call, in the frame decoder, stood between a
  peer-chosen filename and the disk: the receiver kept the joined destination
  path verbatim, so anything reaching it another way could write outside the
  download folder. Nothing did — but nothing pinned that, either, and it is the
  path both apps take.
- **Malformed text and filenames from a peer are refused instead of repaired.**
  Invalid bytes were being replaced with `�`, three bytes for one, which meant a
  message could decode to three times the size its declared limit allowed and
  two different messages could arrive under the same filename.
- **A frame with extra bytes appended is no longer treated as the frame without
  them.** This applied to the identity proof exchanged during a handshake, which
  is read before there is any decision about whether to trust the peer.
- **Rate limiting no longer treats every IPv4 caller as one caller.** On a
  server listening on IPv6, all IPv4 connections shared a single budget, so one
  address could have used up everyone's. Not reachable in the shipped relay,
  which listens on IPv4.
- **A community server can no longer be made to leak memory without bound**, by
  starting large uploads and finishing them short. The abandoned data is now
  released, and it no longer bought the sender an extra upload slot each time.
- **A community server can no longer plant a message among your unsent ones**,
  which let it steer which message a "not sent" error took off your screen.

### Performance

- **The desktop app no longer refetches every conversation four times a
  second while a file transfers.** Transfer progress now has its own light
  event; only the transfer list is refreshed. Message times use one cached
  formatter instead of building one per message per refresh.
- **One very large message no longer slows everything down.** The sidebar
  preview is cut to 200 characters, the chat pane shows at most 256 KiB of a
  message (with a note; the history keeps all of it), and the terminal client
  draws at most 8 KiB of one.
- **The terminal client no longer rewrites its whole history every 30
  seconds.** It saves only when something changed, and writes in the
  background instead of freezing the interface; saving also makes three fewer
  full copies of the history.
- **Joining a community with a long channel is no longer quadratic.** History
  pages are merged in linear time.

- **Sending or downloading a large file on a community server no longer slows
  the server down for everyone else.** Both moved their bytes while holding the
  lock that every other member's messages wait behind, so one 100 MB transfer
  stalled the whole community for its duration. The bytes now move outside it.
- **A download was reading the entire file for each small piece it sent** —
  about 160 GB of disk reads for one 100 MB file.
- **A community server's database no longer syncs to disk several times per
  message.** It ran SQLite in its slowest durable mode, one commit per
  statement and a fresh parse of every statement, all while holding the lock
  every member waits behind — enough to cap a whole community at a few dozen
  to a hundred messages a second. It now uses write-ahead logging with
  `synchronous=NORMAL` (safe against a crash; a power cut can lose the last
  few commits, never corrupt the file), caches its statements, and commits
  each change — a DM, a channel deletion, an upload — as one transaction, so a
  crash part-way through can no longer leave half of it on disk.
- **A community server's memory no longer grows with its entire history.**
  Every message ever posted was kept in memory and re-read at every start.
  The server now keeps only the newest few hundred messages of each channel
  and conversation in memory and reads older pages from its database when
  someone scrolls back; startup reads only those tails, and one damaged
  message in the database is skipped instead of stopping the server from
  starting. Catching up on a long channel no longer scans it from the first
  message for every page.

### Fixed

- **A slow community member's app could silently stop receiving messages.**
  When a member fell 256 updates behind, the server stopped sending them
  broadcasts, DMs and directory changes, but left the connection open and
  kept answering their requests — so the app looked connected while nothing
  new ever arrived, and they could be shown offline while still there. The
  server now closes such a connection, so the app reconnects and catches up.
- **TUI: a peer could be trusted by accident.** The fingerprint prompt opens on
  its own, under whatever you are typing, and `y` or `Enter` accepted it. It
  now takes `Ctrl+Y` / `Ctrl+N`; `Esc` puts it away without answering.
- **TUI: dismissing the first-run password prompt lost everything.** No
  identity was ever saved, so every launch was a new peer and the previous
  history was overwritten. The prompt can no longer be dismissed (`Ctrl+Q`
  quits).
- **TUI: `:set-password` replaced the password without asking for the current
  one.** It now only protects an unprotected identity; `:change-password
  <current> <new>` changes an existing one.
- **TUI: a multi-line paste was typed as keystrokes**, sending each line and
  running any line that started with `:`. Bracketed paste now inserts text.
- **TUI: a startup error or panic left the terminal in raw mode** on the
  alternate screen, hiding the error message. The terminal is restored first.
- **TUI: community messages could be posted but never read.** The `:party`
  pane now lists channels and direct-message threads and shows their messages.
- **TUI: joining a community froze the interface** until the connection
  succeeded or timed out. It now connects in the background.

- **A message could go to a conversation other than the one on screen.** When
  you switched conversations quickly, a slow load of the previous one could
  replace the screen while the message box still sent to the new one. The
  app now ignores stale loads and only sends to the conversation shown.
- **An unreadable history file is no longer replaced with an empty one.**
  If the history could not be read — written by a newer version, not fully
  downloaded from a cloud folder, damaged — the app carried on with no
  conversations and saved that emptiness over the file at the first
  opportunity, losing every conversation, contact and verification. Now
  nothing is saved over it: the app says so (a banner on desktop, the status
  line in the terminal app) and lets you either restore the file or keep it
  aside under a new name and start a new history.
- **Image previews no longer fail to appear while another file is
  transferring.** Each progress update cancelled the preview being loaded and
  marked it as already fetched, so it was never shown.
- **Saving a community download in the terminal app no longer overwrites a
  file** that appeared under the same name in the meantime, and no longer
  freezes the interface while a large file is written.

- **Conversations no longer drop when both people send at once.** A message
  that was half-received when the app started sending was thrown away, and the
  connection died with "packet size exceeds limit". The same loop could also
  stall for good when both sides sent a lot at the same moment (two file
  transfers crossing), and a peer that vanished without closing the connection
  was never noticed.
- **Reconnecting to someone by address continues the same conversation** instead
  of opening a second, empty one beside it.
- **Refusing a changed safety code in the terminal app no longer deletes the
  conversation** and its history. Refusing a brand-new contact in the desktop app
  no longer leaves an empty conversation behind.
- **Sending a second file before the first was accepted no longer destroys the
  first.** Several offers can now wait for a decision at once; together they
  are still capped at 64 MiB per conversation.
- **Communities:** the connection no longer drops while a large file downloads
  and you keep posting; a refused post or upload is taken off the screen
  instead of someone else's message; a refused upload no longer sends its bytes
  under the next upload; one server error no longer cancels every download in
  progress; a member who disconnects while the server is writing to them is shown
  offline and their upload space is released.
- A "Host on :port" listener is no longer saved to history, where it came back
  after a restart as a conversation waiting for a peer with nothing listening.
- `:connect [::1]:port` works in the terminal app.
- A relay host whose wait expired can no longer delete a new host's slot that
  uses the same code.
- **A file upload that fails at the last moment no longer leaves its data on the
  server.** Uploads are also now counted against the storage limit while they
  are still arriving, so a burst of them can no longer fill the disk well past
  the configured ceiling before being refused. Re-uploading a file the server
  already holds is still free, as it always was.
- **Permission to post a file is re-checked when it finishes arriving**, not
  only when it starts. On a large upload those are minutes apart, and someone
  whose access was removed in between still had their file posted.
- **Closing one device no longer cancels uploads in progress on another.** If
  you were signed in to a community from a laptop and a phone, closing either
  one stopped both.
- **A file transfer interrupted by deleting the conversation now cleans up after
  itself.** The partial download was left in your downloads folder with nothing
  to remove it.
- **The same contact added twice, with their code written in different letter
  case, is recognised as one person** rather than becoming two entries with
  separate trust.
- **A relay connection that times out waiting for the other side now says so.**
  It used to just close, so an expired invite looked exactly like a broken
  relay — and the used-up slot was left behind, blocking that code from being
  reused.
- **A device on your network that changes address is listed at the new one.** It
  used to keep its old entry forever, and a machine on two networks was only
  ever shown on one of them. The list of nearby peers is also now capped, so
  nothing on the network can grow it without limit.
- **The app came up as a blank window when run from source** (`tauri dev`
  only — never in a release build). The content-security policy added in 1.16.0
  blocked the script the dev server injects, so every screen was empty with
  nothing on it to explain why. Packaged builds keep the strict policy.

### Added

- **Smoke tests that actually start the app.** Everything else tested pieces;
  nothing loaded the page, which is how a blank window passed 844 tests and 15
  CI checks. A headless browser now opens both the dev server and a production
  build and checks the app mounted and logged nothing.
- **Two more fuzz targets, at the earliest points a stranger can reach**: the
  4-byte length prefix every packet starts with (before any handshake or
  decryption) and the identity proof (read before any decision to trust a
  peer). The seed corpus that makes those runs productive is now tracked in the
  repository, with a test that fails if a seed stops being valid input.
- **The minimum supported Rust version is now checked by CI**, rather than only
  being written down.

### Changed

- **Internal cleanup, no behaviour change intended:** the P2P handshake now
  exists once instead of three times (`core/src/network/session.rs`); the
  invite-link format is defined once in `core/src/identity/invite.rs` instead of
  in the generator, the parser and a test helper separately; the terminal app's
  command handler is split into one method per command, and its usage errors
  now come from the same table as `:help`; the community server's state module
  is split into state, blob storage, database and tests. The connection prompt
  now names the peer as `host:port` rather than the bare host, matching relayed
  connections.

- Blank messages (in conversations and communities) and blank conversation names
  are refused. Addresses with port 0, an empty host, spaces, or a pasted URL are
  refused when entered, rather than failing later with a confusing error.
- Releases are now built, signed and verified before the release page becomes
  visible, and the provenance signature covers exactly what the build produced —
  including `SHA256SUMS`, which was previously the one unsigned file. See
  SECURITY.md for how to check it.
- The declared minimum supported Rust version had gone stale: it said 1.86,
  which no longer built. It is now 1.90 (see Dependencies) and CI checks it.
- CI runs on Node 22 (Node 20 is out of support), gives every network-touching
  step a timeout so a hung download fails instead of occupying a runner for six
  hours, and no longer builds the whole workspace on three platforms to check a
  Markdown file.
- A change that touches only the desktop shell's Rust code (`desktop/src-tauri/`)
  now also runs the frontend tests. Those include the check that the commands
  the web UI calls match the names and arguments the Rust side declares, and it
  used to be skipped for exactly the change most likely to break it.
- The release workflow's desktop build no longer hands the Tauri build action a
  release tag and token. Given those, the action tries to create the GitHub
  release and upload to it itself, which the build jobs' read-only token cannot
  do, and which would bypass the sign-then-publish step even if it could. It now
  only builds; the attest job remains the one place that publishes.

### Dependencies

- X25519 key exchange 2.0 → 3.0, which also removes a duplicate copy of the
  underlying elliptic-curve implementation: there is now one rather than two
  compiled into every build.
- SQLite (`rusqlite`) 0.39 → 0.41 (see Security), `mdns-sd` 0.20 → 0.21, `base64` 0.21 → 0.22.
  `base64` is now built without its default features, so the app no longer
  carries a second allocator-level code path it never calls.
- Ten security advisories that had been accepted with a written justification
  were withdrawn upstream in August and are no longer acknowledged here.
- Argon2 0.5 → 0.6 (the password hash that protects `identity.json`). Its
  defaults and explicit parameters produce byte-identical keys to 0.5, so
  existing identities keep unlocking. Tauri and nine other Rust crates move to
  their latest minor releases; the five `unic-*` advisories they used to pull
  in no longer apply and are no longer acknowledged.
- The minimum supported Rust version is now 1.90, which the current Tauri
  releases require.
- Desktop front-end: React DOM 19.3, Vite 8.3, Vitest 5, lucide-react 1.46,
  Testing Library DOM 10.4.2.

### Documentation

- **The design for server-side encryption tiers** (`docs/server_tiers.md`)
  replaces the earlier asynchronous-delivery sketch. Direct peer-to-peer
  messaging is unchanged and stays end-to-end encrypted; the proposal is about
  what a *community server* can see, with three settings — none, private
  messages only, or everything. It is a design, not a shipped feature.
- Corrected the documented limit on message size. `MAX_TEXT_MESSAGE_BYTES`
  (64 KiB) was described as a hard cap on a message; it is the threshold above
  which a message is split, and the real ceiling is about 24 MiB.
- **Verifying a new contact now starts with the six-digit + emoji code** in the
  user guide, the tutorial and SECURITY.md, matching what both apps show. The
  64-character fingerprint and the safety grid are described as the advanced
  check. The tutorial's `y`/`n` keys are corrected to `Ctrl+Y`/`Ctrl+N`.
- `docs/protocol.md` now lists every community (Party) request and response
  and documents chunked upload and download, and per-file permissions, as they
  ship. It previously said chunked transfer was not implemented.
- The community server's build output is `target/release/server` (shipped as
  `p2pem-server`), not `target/release/messenger-server` as the user guide said.
- THREAT_MODEL no longer says invite expiry is unenforced. Signed invites are
  refused after 30 days; what is missing is revocation before that.
- CONTRIBUTING now has one command that runs the same checks as CI
  (`cargo nextest run --workspace --profile ci`, doctests, and the frontend lint
  and tests), and DEVELOPER_GUIDE, the PR template and the README agree with it.
- Smaller corrections: `docs/platform_spec.md` "Current State" re-verified at
  1.16.2, and stale egui references removed from `design/tokens.json` and the
  desktop crate's `Cargo.toml`.

## [1.16.2] - 2026-08-20

> **Security release.** Fixes a flaw that let someone sending you a file hide
> that it was a program. If you are on Windows, update. Earlier versions are
> affected; there is no configuration change that avoids it.

### Fixed

- **Times could show as "Invalid Date" beside a message**, and a message with no
  timestamp was dated 1 January 1970. Both looked like the message itself had
  been damaged. A message with no recorded time now simply shows no time.
- **Nearby peers on your network could linger after leaving, or disappear when
  someone else did.** Removal matched names loosely, so a peer called "laptop"
  could vanish because "laptop-alice" went away. Only applies with LAN discovery
  turned on.
- **Password managers were not told which password a field wanted**, so they
  could offer to fill your existing password into a new-password box, or offer to
  invent one while you were trying to unlock.

### Security

- **Someone sending you a file could hide that it was a program.** The app warns
  before opening a file a peer sent that your system would *run* rather than
  show — that warning is the only thing standing between a received attachment
  and code executing as you. A filename could be crafted so the check saw no
  extension while Windows created the file as an executable anyway, and the
  warning never appeared. The sender chooses the filename, so this needed no
  cooperation from you beyond opening what looked like an ordinary file. Fixed by
  deciding the final name before the check runs, so the name that is inspected is
  the name that reaches the disk. Windows was affected; macOS and Linux were not,
  as neither drops a trailing dot from a filename.
- **Your identity fingerprint is no longer broadcast on the local network.** With
  LAN discovery on, it was included in the advertisement and read by nothing —
  which told every device nearby which identity was at which address. Discovery
  only ever supplied an address; the safety code is still what decides trust.
- **A received file can no longer overwrite one that appears while it is being
  saved.** The name is now claimed atomically rather than checked and then used.
- **Rate limiting counts IPv6 by network, not by address.** A single ordinary
  IPv6 allocation contains billions of addresses, so counting one at a time meant
  the limit could be stepped around.
- **A relayed conversation whose peer disappears without disconnecting is now
  cleaned up** instead of holding the relay open indefinitely.

## [1.16.1] - 2026-08-20

> **Breaking for Communities, again.** `FileEntry` gained a permissions field.
> The wire format has no field tags, so a client and server on different versions
> cannot read each other's file listings — the list arrives and is discarded,
> with the Drive appearing empty rather than erroring. Anyone self-hosting a
> community server has to restart it on this version, and their members have to
> update too. Direct peer-to-peer conversations are unaffected.

### Added

- **Per-file permissions in communities.** A shared file now carries four
  separate rights — see it, download it, remove it, share it on — set for
  everyone who can reach it or for one person. Seeing that a file exists is no
  longer the same as being able to download it. You can only pass on what you
  hold yourself, and you keep full control of anything you shared.
- **Sharing a file on without re-uploading it.** The server stores each file
  once, so posting one you already have into another channel or DM costs
  nothing and takes no time.
- **The app is usable with a keyboard and a screen reader.** A skip link jumps
  straight to the message box instead of making you tab past the toolbar, five
  navigation buttons and every conversation you have. The conversation list is
  announced as a list, with each row saying how many unread messages it has and
  whether the person is verified — until now those were a coloured dot and a
  bare number, invisible to a reader.

### Changed

- **Long conversations no longer redraw constantly.** An open thread was
  re-rendering every message several times a second for as long as the app was
  running. Nothing looks different; it just stops costing battery.

- **Connections are now signed with Ed25519** where both sides support it,
  falling back to the previous RSA signature for older peers. Handshakes carry
  64-byte signatures instead of 256 and verify faster. **Your safety number is
  unchanged** — contacts you have already verified stay verified, and nobody
  needs to re-check anything.

### Fixed

- **A private channel's messages reached every connected member.** They were
  correctly kept out of the channel list and refused its history, but each
  message posted still arrived at their client as it was sent. Restricted
  channels are now delivered only to the people allowed to read them, and the
  fix is covered end to end rather than only in the layer that decides it.
- **A community could quietly stop updating until you reconnected.** If a
  message arrived at the same moment you were sending one, the connection could
  desynchronise and go silent — new channels never appeared, messages stopped
  coming in, and nothing said anything was wrong. The busier the community, the
  more likely it was.
- **Adding someone from an invite link in "New connection" never connected.**
  It saved the contact and then reported "Saved undefined to contacts" instead
  of dialling them. Pasting the same link into the Contacts pane always worked;
  this path did not.
- **A file permission you turned off could turn itself back on.** Removing
  someone's ability to see a file did nothing if they could still share it on —
  the switch moved back and the only way through was to guess the right order.
- **The Contacts pane could come up blank** instead of showing your contacts.

### Security

- **A wrong connection password no longer reveals its length.** The check
  answered a wrong-length guess faster than a wrong-character one, which tells
  an attacker how long the password is before they start guessing it.
- **A peer can no longer grow the app's memory without bound** by connecting
  repeatedly from changing addresses. The list of recent connections is now
  capped, and the addresses knocking hardest are the last to be forgotten.
- **One member can no longer flood a community with channels.** Creating them is
  limited per person, so a single member cannot fill the server's channel list
  and leave everyone else unable to make one.
- **The desktop app declares a content security policy in the page itself**, not
  only in the shell that loads it, so it holds wherever the page is opened.

## [1.16.0] - 2026-08-19

> **Breaking for Communities.** `MemberInfo` gained a role and `ChannelInfo` a
> member list, so community clients and servers must ship together. Anyone
> self-hosting a community server has to restart it on the matching version.

### Added

- **Roles on community servers.** Guest, Member, Admin and Owner, enforced by
  the server. The first identity to join owns the server — the operator starts
  it and then joins it, which is the only bootstrap that does not need an admin
  to already exist. A role can only ever be granted below your own and the owner
  can never be demoted, so an admin cannot take a community from the person
  running it. Admins get an inline role picker in the member list.
- **Channel kinds that actually do something.** Private channels are limited to
  the members you pick and are not even listed to anyone else; locked and
  announce channels are readable by everyone and writable by admins. A new
  dialog creates channels of a chosen kind and changes an existing channel's
  access; admins can delete channels.
- **A Drive panel** listing every file shared in a community you can see, with
  who shared it, where, when, and how large, plus a bar showing how much of your
  storage allowance you have used.
- **Deleting shared files.** Both the person who shared a file and an admin can
  remove it; the storage it occupied is genuinely reclaimed once nothing else
  references it. Deleting a channel releases the files shared in it.
- **Storage allowances.** Each member gets 128 MiB by default alongside the
  existing 1 GiB server-wide ceiling, because a single ceiling let whoever
  filled it first deny file sharing to everyone else. Admins are exempt. Sharing
  one file into several channels counts once.
- **An activity log** for admins, recording role changes, channel changes and
  file deletions.
- **Large files in communities.** Sharing was capped at 4 MiB — the most that
  fits in one message — and anything bigger was simply refused. Files up to
  100 MiB now stream in chunks. The server is told the size first and can refuse
  on space, allowance or permission before a byte moves, so a file that will be
  rejected costs a moment instead of the whole upload. Nothing changes in the
  UI: picking a big file just works now.
- **A Communities pane in the terminal client** (`:party`), showing each
  community's channels and their access rule, its members with roles and
  presence, the files you can see, and your storage use. With commands to match:
  `:party-files`, `:party-role`, `:party-channel-access`,
  `:party-delete-channel`, `:party-delete-file` and `:party-audit`.

### Fixed

- **A private channel's messages were sent to everyone.** Members who were
  correctly denied the channel — it did not appear in their channel list, and
  its history was refused — still received every message posted to it as it
  arrived. Restricted channels are now delivered only to the people allowed to
  read them.
- **A community that predates roles could not be administered.** Upgrading left
  every existing member an ordinary member, and since only an admin can promote
  anyone, the operator was locked out of their own server's governance
  permanently. Such a server now appoints an owner on first load and records it
  in the activity log.
- **Sharing the same file twice in one place leaked storage.** Only one of the
  two shares survived a restart, while the file still counted both, so deleting
  the visible one could never free the space.

- **The member list is live again.** Nothing announced a join or a disconnect,
  so your view of who was in a community was frozen at the moment *you* joined:
  people who arrived later never appeared, and the online dots never moved.
- **Closing one window no longer shows you as offline** when you have the
  community open somewhere else.
- **A direct message sent from one device now appears on your others.** Channel
  messages always did; DMs were delivered only to the recipient, so the copy on
  your second device never arrived.
- **A file the server failed to store is no longer offered as if it worked.**
  The write error was logged and swallowed, so the upload was acknowledged, the
  file appeared in the channel for everyone, and every attempt to download it
  answered "unknown file" — permanently.
- **Presence and role changes reach the screen.** The desktop app decided
  whether the Communities view had changed by counting members and channels, so
  anything that changed a member without changing the count — going offline,
  being promoted — never triggered a refresh.
- **Saving a file from the Drive panel** proposed `undefined` as its name.
- **Returning from the Drive or activity log** left the conversation scrolled up
  instead of at the newest message.
- The role picker offered choices the server refuses (an admin could select
  `admin` for another admin); it now offers only what will be accepted.

### Security

- **`h2` updated for RUSTSEC-2026-0258** — before 0.4.16 it queues empty DATA
  frames without limit, which can exhaust memory or panic. It reaches the app
  through UPnP NAT traversal and through Tauri's HTTP stack.

### Documentation

- `docs/protocol.md` now documents the Party wire contract: framing and replay
  protection, the authorization model, the request/response sets, history
  paging, and the file rules.

## [1.15.0] - 2026-08-01

> **Breaking, and the point of the release: P2PEM ships one desktop app.**
> The egui GUI is gone. Releases now lead with P2PEM Desktop (Tauri + React)
> installers and a clearly-secondary tools archive, instead of two similar-looking
> desktop apps with nothing saying which to install. The desktop app uses its own
> data directory, so it does **not** inherit an identity from the retired GUI —
> export a backup from the old app first if you want to keep that identity.

### Removed

- **The egui/eframe desktop GUI** (`client/src/gui/`), along with the
  `eframe`, `egui`, `egui_commonmark`, and `egui_tracing` dependencies and the
  now-unused `rfd`, `emojis`, and `windows-sys` entries. `cargo tree` shows no
  egui anywhere in the workspace, which also removes the egui-winit/wayland half
  of the Linux dependency and advisory surface.
- The hand-rolled Windows packaging (`setup.iss`, `build-and-package.ps1`),
  which hardcoded the retired binary.

### Added

- **Unread counts survive a restart.** `Chat::read_count` is persisted inside
  the encrypted history, so a message that arrived while the app was closed is
  still unread on the next launch. Previously the desktop app seeded "already
  seen" from the current message totals on first load, quietly marking
  everything you were away for as read.
- **A boot screen that can explain itself.** A slow or failed startup used to
  render a permanently blank window with no message and no recovery. It now
  shows a spinner, then the actual error with a retry button, and retries
  automatically with backoff.
- **First-run identity backup.** After creating an identity the app offers to
  save the (already encrypted) backup file, with the reason attached. Settings
  now states whether a backup has ever been made and when.
- **`P2PEM Tools` release artifact** — the terminal client and community server
  in one archive per OS, for self-hosters.
- **Design-token drift guards** replacing the one lost with the egui theming
  module: `desktop/src/lib/tokens.test.js` checks the shipped CSS against
  `design/tokens.json`, and a Rust test checks the TUI brand accent and the
  frozen safety-grid palette.
- **A get-started panel on first run.** With no conversations, the chat pane
  used to say "Select a conversation" — with nothing to select. It now explains
  why the first connection needs a deliberate step (no accounts, no directory)
  and offers the three real paths, each opening the connection dialog on the
  right tab, plus what the six-digit verification code is for.
- **A supply-chain CI gate** (`cargo deny --all-features check` + a secret
  scan), so the accepted-risk list cannot quietly go stale.
- Dialogs keep Tab inside them and hand focus back to whatever opened them.
  `aria-modal` told assistive tech the page behind was inert but did nothing to
  stop Tab walking into it, so a keyboard user could end up typing into
  something hidden behind the scrim.

### Changed

- **The release page tells you what to download.** The workflow composes a body
  with a per-OS table before any artifact uploads.
- **History writes are halved.** Every mutating command saved immediately, then
  the poll loop saw a signature it had not recorded and wrote the identical
  bytes again — two full, fsynced, O(total-history) rewrites per user action.
  The save marker is now shared between them. On top of that the encrypted
  history is serialized compactly instead of pretty-printed; the indentation was
  never read by anyone (the bytes are encrypted immediately) but was paid for on
  every rewrite. The whole file is still re-encrypted whenever the conversation
  surface changes — that cost is inherent to the current format and is now
  documented as a known limit rather than left implicit.
- **Password floor raised to 12 characters**, enforced in `Identity::encrypt` so
  no front-end can set a weaker one — the screen used to coach "12+" while
  accepting four. `decrypt` is deliberately unaffected, so existing identities
  still open. The set-password screen now reads the floor from the backend and
  names the specific problem instead of silently doing nothing.
- **The client binary is the terminal client.** `--gui` exits with a pointer to
  the desktop download rather than starting a different interface than asked
  for. It is a console-subsystem binary now, so the Windows console juggling is
  gone.
- Desktop notifications are titled with the conversation name, and an incoming
  file now raises one too.
- The identity avatar in the rail opens Settings (it was a button with no
  action).

### Fixed

- **An interrupted write can no longer destroy your identity and all your
  history.** `identity.json` was written in place (truncate, then write), and any
  failure to *read* it back — including the empty file a crash or power loss
  could leave — was treated as a reason to silently generate a brand new
  identity. Because the history key is derived from the private key, that one
  cascade produced: unreadable message history, a changed fingerprint for every
  contact who had verified you, and an app that looked freshly installed. Now
  every identity write is atomic and `fsync`ed (temp file, same directory,
  rename, `0600` from creation), and an identity file that exists but cannot be
  read is a hard, explained error that leaves the file intact for restoration
  from a backup. The encrypted history uses the same atomic write, which
  previously renamed without ever flushing.
- **A failed migration no longer leaves your messages readable on disk.**
  Migrating a legacy plaintext history deleted the old file and, if the delete
  failed, logged a warning and carried on — leaving every message in the clear
  with no indication. It now truncates the file to remove the content when it
  cannot be unlinked, and raises a visible error naming the file if even that
  fails.
- **Loading history replaces state instead of merging into it**, so a deleted
  chat cannot reappear after a reload. Live host placeholders are preserved.
- **The terminal client honours the notification focus gate too.** It reports
  presence based on recent keyboard interaction, since a terminal cannot report
  window focus portably; going idle restores notifications for every
  conversation.
- **Community unread counts survive a restart**, the same defect as the
  direct-message counts and fixed the same way: read marks are remembered rather
  than re-seeded from whatever the server replayed on rejoin.
- Dangerous-path checks on a loaded config compare **path components** instead of
  substrings, so `/usrdata` and a directory named `my..files` are no longer
  rejected, while `/var`, `/root`, `/boot`, `/proc`, `/sys`, `/dev` and
  `ProgramData` now are.
- A panic elsewhere in the process can no longer freeze the desktop app: the
  identity mutex recovers from poisoning instead of panicking on every
  subsequent access, which previously killed the event loop outright.
- **The fingerprint prompt can no longer be dismissed without answering it.**
  Escape or a click outside cleared it while a live session sat waiting on the
  decision — the peer hung with no explanation and the prompt reappeared on the
  next poll, reading as a bug. Verify and Reject are now the only ways out, with
  a quiet escape hatch that appears only if confirming actually fails (the
  session went away), and closing that trusts nothing. Reject is also no longer
  styled as an afterthought: refusing a connection you could not verify is the
  correct action, not an edge case.
- **Desktop notifications no longer fire for the conversation you are reading.**
  The setting promises "notify when a message arrives in the background", but
  every received message raised a popup regardless of focus. The shell now
  reports focus + open conversation to `ChatManager` via `set_ui_presence`, and
  `should_notify_for` gates on it.

### Documentation

- **Every accepted advisory now names the path that reaches it**, verified with
  `cargo tree --target all -i` rather than asserted. The `quick-xml` entry in
  particular was wrong: the vulnerable version is reached only through
  `rfd → wayland-scanner`, a build-time proc macro parsing XML vendored inside
  the crate, never linked into the shipped binary — not "transitively via
  Tauri", whose own path already resolves the fixed release. Stale entries left
  over from the egui stack (`epaint` fonts, `ttf-parser`, the `image` AVIF
  chain) were removed rather than left to suppress future findings.
- `SECURITY.md` no longer claims the desktop crate has no automated tests (it
  has 16, run by CI on Linux and macOS), states plainly that the "medium"
  posture is a **self-assessment** rather than an audit, and lists the lack of
  offline delivery for direct P2P as a real limitation.
- `docs/platform_spec.md` no longer says the Tauri binary is absent from the
  release pipeline; phases E and F are marked done, and §14 now lists the honest
  remaining gaps (no mobile client, no offline P2P delivery, self-hosting
  required for WAN, no third-party audit) in order of cost.
- README rewritten around one download, with an explicit "honest limitations"
  section. User guide, tutorial, architecture, developer guide, and `CLAUDE.md`
  updated to the single-app world.

## [1.14.0] - 2026-07-24

### Added

- **File messages are no longer dead ends (desktop).** A finished file card
  can be clicked to open the file with its default app, and a folder button
  reveals it in Explorer/Finder/file manager. The webview only ever passes
  (chat id, message id) across the bridge — never filesystem paths.
- **Inline image previews (desktop).** Received and sent images (PNG, JPEG,
  GIF, WebP, BMP up to 4 MiB) render as a thumbnail right in the chat; click
  the thumbnail to open the full image. SVG is deliberately excluded (it can
  carry scripts).
- **Links in messages are clickable (desktop).** http(s) URLs in message
  text open in the system browser. Only web URLs launch — the scheme is
  whitelisted at the bridge, so a peer cannot make a message open `file:` or
  app-scheme links.
- **Time you can actually see (desktop).** Threads now show day separators
  ("Today", "Yesterday", full date), file cards show their time, and the
  conversation list shows when the last message arrived (time today, weekday
  within a week, date otherwise).

### Security

- **Unlock no longer reveals how the identity file is protected.**
  `Identity::decrypt` used to try up to three Argon2 configurations in turn —
  the parameters recorded in the file, then two older defaults — so an unlock
  cost one, two or three ~1 s derivations depending on how the file happened to
  be written. Anyone able to time the unlock locally learned which
  configuration protects the private key, which narrows an offline attack on a
  stolen identity file. Recorded parameters are now the only ones tried: one
  derivation, and a failure is a failure. Files written before the parameters
  were recorded still open (the two historical schemes are tried for them
  alone), and that costs nothing in secrecy — the absence of the field is
  already visible in the file. Closes #33.

- **Identity files can no longer demand unbounded work at unlock.** Argon2
  cost parameters read from `identity.json` are now checked against
  application limits (1 GiB memory, t≤16, p≤16) before use. The RFC's own
  limits run to terabytes, so a corrupted or hostile file could previously
  make unlock allocate gigabytes — and with recorded parameters now
  authoritative, nothing else would have caught it. The bounds sit far above
  what the app writes (64 MiB, t=3, p=4).

## [1.13.0] - 2026-07-21

### Added

- **Real TCP hole punching over the relay.** The relay rendezvous now
  coordinates a genuine direct connection between two peers instead of only
  forwarding their traffic. When both sides are punch-capable, the server
  hands each the other's observed public endpoint plus LAN candidates and the
  peers perform a TCP simultaneous open (reused source ports, token-tag
  validated, host-led socket selection — `core/src/network/punch.rs`); the
  relay then carries no session bytes at all. It falls back to bridged
  forwarding only when punching fails (symmetric NAT, CGNAT, filtered
  networks). UIs label a punched session `p2p:<addr>` (Direct badge) vs
  `relay:<server>`. The control protocol is append-only, so new clients and
  servers stay wire-compatible with pre-punch peers in both directions;
  `P2PEM_NO_HOLEPUNCH=1` forces the bridged path.

- **Short Authentication String (SAS) verification.** Peer verification now
  leads with a six-digit + three-emoji code derived from the handshake
  transcript (`derive_sas`), which both peers compute identically — an active
  MITM's two handshakes yield two different codes. Users read the short code
  aloud instead of comparing a 64-character fingerprint; the full
  fingerprint / safety grid is demoted to an "advanced" section. Surfaced in
  the egui dialog, the TUI overlay, and the desktop Verify panel.

- **Delivery receipts.** New backward-compatible `Ack` protocol frame:
  receiving a text (or finalizing a file) acknowledges the sender, whose
  message gains a ✓ in all three UIs (`Message.delivered`, persisted). Peers
  that predate the frame drop it harmlessly. See `docs/protocol.md`
  § Delivery receipts.

- **File-transfer cancellation.** Either side can abort an in-flight transfer
  via a new replay-protected `FileCancel` wire frame. Sends stream from a
  background task (a large send no longer freezes the app) over a bounded
  outbound lane, so a slow peer paces the disk reader with real backpressure
  instead of buffering the whole file in memory; the send stops promptly on
  cancel and the receiver discards its partial file. Cancellable from the
  egui transfer bar, the TUI Transfers overlay (↑/↓ select, `c` to cancel),
  and the desktop transfer cards, in both directions.

- **Incoming files now require acceptance.** The `auto_accept_files` setting
  (default off) is finally enforced: an incoming file is held (spooled to a
  temp file) until accepted — Accept/Decline in the egui transfer row, the
  desktop transfer bar, and new TUI `:accept`/`:decline` commands. Declining
  deletes the spool. The toggle is now exposed in the desktop Settings too.

- **Contact trust lifecycle.** Accepting a TOFU prompt promotes the matching
  contact to Verified, and contacts can now be blocked/unblocked (egui
  contacts window, desktop contact cards): a blocked contact's connections
  are auto-refused, its live sessions torn down, and outbound dialing
  refused. The desktop app also gains contact deletion.

- **Editable display name and identity backup.** Your display name can be
  changed (Settings in egui and desktop, `:name` in the TUI) — invite links
  stop advertising everyone as "User" — and every UI can export a backup copy
  of the encrypted `identity.json` (`:backup <path>` in the TUI).

- **Multi-address invites (payload v4).** Signed invites can carry every
  reachable candidate address in priority order — the UPnP external address
  first, the LAN address second. A connecting peer tries each in turn with a
  bounded 10-second per-attempt timeout (a warning toast marks each
  fallback), so the same invite works from both the internet and the local
  network. Fully backward compatible in both directions: pre-v4 clients read
  the primary `address` field, and v4 clients keep verifying old invites (the
  new field is omitted from the signed bytes unless it carries ≥ 2 entries,
  mirrored on both the signing and verifying side). Contacts store the
  candidate list (`Contact.addresses`; old history files load unchanged).

- **NAT traversal (opt-in).** With the new "UPnP port mapping" setting
  enabled, hosting asks the router to forward the listening port and
  discovers the external IP; generated invites then carry the
  internet-reachable address instead of the LAN one. UPnP/IGD is tried first,
  then NAT-PMP (RFC 6886). The mapping is renewed automatically and removed
  when hosting stops; carrier-grade / double NAT (a private "external" IP) is
  detected and reported so the user falls back to a relay. Off by default —
  enabling it opens a router port and embeds the public IP in shared invites.
  Exposed in all three UIs (egui Settings, desktop Settings, TUI
  `:set upnp on|off`).

- **Signed invites now expire.** An invite older than 30 days is rejected at
  import with a clear error; the timestamp is covered by the signature, so it
  cannot be back- or forward-dated without breaking verification
  (future-dated invites beyond a 1-hour clock-skew allowance are rejected
  too). Legacy v1 unsigned invites carry no timestamp and still import with
  the existing warning.

- **Desktop P2P parity.** The Tauri app catches up with the egui app on every
  networking front: optional connection passwords on direct Host/Connect,
  auto-rehost after an accepted connection consumes the listener,
  auto-reconnect of saved contacts on unlock, the address to share shown
  right after "Start hosting" (LAN + UPnP external once resolved), and LAN
  peer discovery (mDNS browse + advertise, gated behind the new
  `enable_mdns` toggle, off by default) with a "Nearby peers" list in the
  connect pane.

- **Desktop conversation lock, diagnostics, and in-app help.** A titlebar
  toggle refuses new incoming peers (stops the listener, unregisters the
  mDNS service, pauses auto-rehost) like the egui menu toggle; Settings gains
  a Support section (diagnostics bundle export + open data folder) and a
  "How P2PEM works" explainer covering connecting, the SAS verification
  ritual, and delivery checkmarks.

- **File-transfer progress in every UI.** The egui GUI shows a live progress
  bar above the chat input and the TUI shows a percentage in the message-view
  title, matching the transfer bar the desktop app already had.

- **New logo and brand identity.** A speech-bubble + linked-dots mark in a
  teal-to-indigo gradient replaces the RSA-era icon everywhere: the Tauri
  icon trees (Windows/macOS/iOS/Android), the installer icon
  (`encodeur_rsa_icon.ico` → `app-icon.ico`), the egui window icon (new — the
  window previously had none), the web favicon, and the GitHub social
  preview. macOS bundles now declare `CFBundleIconFile` and ship a proper
  `.icns`.

- **Rose theme** joins Light/Dark/Midnight/Forest in the egui theme picker
  and the TUI (`:set theme rose`), and **canonical design tokens**
  (`design/tokens.json`) become the source of record for brand and theme
  colors, enforced by a test so the token file and the UI cannot drift apart.

- **First automated tests for the desktop frontend.** Vitest covers the pure
  logic modules (`colorgrid`, `partyUnread`, `themes`); `npm test` runs in
  CI's new Frontend Build job.

- **Bridge integration tests for the desktop app.** A new suite
  (`desktop/src-tauri/src/tests.rs`) drives the real Tauri command handlers
  over the mock runtime's IPC — the same path the webview uses — covering the
  auth barrier (no command runs before unlock/set-password), the invoke-key
  contract with `bridge.js` (an argument-name mismatch now fails CI instead
  of silently becoming a no-op in production), settings round-trips,
  display-name validation, conversation-lock semantics, TOFU confirmation
  guards, and the
  invite-link round-trip. The command registration moved into a shared
  `invoke_handler()` so tests and the shipping app can never register
  different command lists.

### Changed

- **Client crate renamed `encodeur_rsa_rust` → `p2pem-classic`.** The last
  RSA-era name is gone: the package, library, and binary are now
  `p2pem-classic` (matching the release artifacts), so a task manager shows
  `p2pem-classic` instead of `encodeur_rsa_rust`. Build commands change
  accordingly (`cargo build -p p2pem-classic`); data directories are
  unchanged, and `RUST_LOG` filters targeting `encodeur_rsa_rust=` must
  switch to `p2pem_classic=`.

- **Release assets renamed to one consistent scheme.** The classic egui
  artifacts drop the mixed `Messenger-Setup-v*` / `messenger-*` naming for
  `P2PEM-Classic_<version>_<platform>-<arch>.<ext>`, matching the Tauri app's
  `P2PEM_<version>_*` convention on the same release page. The versionless
  `P2PEM_*.app.tar.gz` archives are no longer published (the `.dmg` covers
  macOS).

- **The desktop bridge only refreshes the webview on real changes.** The poll
  loop computes signatures of the conversation and Communities surfaces and
  emits `state-updated` / `party-updated` only when they change, instead of
  four times a second unconditionally; transfer progress still ticks live and
  a TOFU prompt always forces a refresh.

- **CI now builds the React frontend** (`npm ci` + `npm run build` in
  `desktop/`); previously a broken frontend could pass CI because the
  committed `desktop/dist/` masked it.

- **Documentation restructured.** Numbered docs renamed
  (`docs/03_architecture.md` → `docs/architecture.md`, `04_protocol` →
  `protocol`, `05_platform_spec` → `platform_spec`); the superseded
  UI-redesign spec under `docs/superpowers/` deleted (its content lives in
  `docs/platform_spec.md` §10); CONTRIBUTING.md owns the contribution process
  and DEVELOPER_GUIDE.md the technical guide without duplication; SECURITY.md
  gains a Supported Versions table and points to GitHub private vulnerability
  reporting; `docs/README.md` documents the product-naming map.

- **Accent colors converged across the three UIs.** egui's Dark and Light
  themes used two different blues by accident; both now use the brand accent,
  Midnight/Forest were realigned to the desktop app's exact hues, and the
  TUI's theme-neutral chrome uses the brand accent instead of terminal cyan
  (semantic colors untouched).

- **Big-file internals split for maintainability** (pure refactors, no API or
  behavior change): the 3,200-line `client/src/app/chat_manager.rs` became
  `client/src/app/chat_manager/` with one module per concern (`connect`,
  `contacts`, `events`, `files`, `invites`, `text`, `tests`), and the desktop
  bridge's command handlers moved from `lib.rs` into `src/commands/` grouped
  by concern (`auth`, `chats`, `connect`, `contacts`, `party`).

### Fixed

- **"File sent" is now confirmed at the wire, not at the queue.** Success was
  reported as soon as a file's frames were queued on the session — the
  transfer could still be in flight (or die with the connection) while the
  sender saw "File sent". The session now reports when the final frame is
  actually written to the socket; only then does the success toast appear,
  and a disconnect with sends still pending shows an honest "File may not
  have been delivered" error.

- **Stuck outgoing transfer on a local file error.** If the file was deleted,
  moved, or became unreadable after a send started, the streaming task told
  the peer to cancel but never updated local state — the transfer row sat at
  "in progress" forever and its handle leaked. It is now marked `Failed`
  (with a toast) and cleaned up.

- **Relay joiner no longer misreads a lost host as a legacy server.** A
  punch-capable joiner whose connection dropped before the first response
  (e.g. the host vanished at the rendezvous) was mistaken for a pre-punch
  relay and pointlessly retried in legacy mode. New relays acknowledge a join
  immediately, so only a genuine legacy server (which stays silent) triggers
  the fallback.

- **Workspace build restored on the declared toolchain.** Pinned `rusqlite`
  to 0.39 — 0.40 pulls `libsqlite3-sys` 0.38, whose build script uses the
  unstable `cfg_select` macro and broke `messenger-server` (and any
  `--workspace` build) on the supported Rust version. Also refreshed
  dependencies in-semver, dropping the yanked `spin`/`core2` pins and picking
  up the `memmap2` unsoundness fix.

### Security

- **X25519 key-exchange hardening.** The handshake rejects an all-zero peer
  public key on parse and a non-contributory (low-order-point) shared secret
  at agreement, so a peer cannot force a predictable session key
  (RFC 7748 §6.1).

- **Remote out-of-memory crash in large-text reassembly fixed.** A peer could
  send a single chunked-text frame declaring a huge `total_chunks`, making
  the receiver pre-allocate gigabytes and abort. The chunk count is now
  capped before any allocation (symmetrically on send), with a bound on
  concurrent partial messages per chat.

- **Session rekey no longer drops active conversations.** A key rotation
  could desync the two peers and tear the connection down — either because
  both sides rotated in the same round trip, or because frames sent under the
  old key were still in flight when the initiator retired it. Rekeying is now
  initiated by a single deterministic side (the host), and the receiver keeps
  the previous key for a bounded window (dropped as soon as a frame decrypts
  under the new key). The host also rekeys on its keep-alive tick, so it
  rotates on schedule even when only receiving.

- **RSA decryption removed from the codebase.** The product never decrypted
  with RSA on the wire (X25519 does key agreement; RSA is signatures only),
  so the unused RSA-OAEP encrypt/decrypt functions were deleted — keeping the
  operation targeted by the `rsa` timing advisory (`RUSTSEC-2023-0071`) out
  of the product entirely. Known cryptographic-design limits (no
  post-compromise security / double ratchet; TOFU without key transparency)
  are now documented explicitly in `SECURITY.md`.

### Removed

- **Group chats.** The feature was an illusion (local-only fan-out over 1:1
  sessions; recipients saw a plain DM, offline members lost messages) and is
  removed until a real wire-level design lands. Old histories containing
  legacy group chats still load and display.

- **Dead code:** the never-constructed `MessageContent::Edited` variant and
  the no-op `NotificationSound` setting.

## [1.12.1] - 2026-07-07

### Fixed

- **Idle sessions no longer disconnect after 5 minutes.** Nothing ever sent
  keep-alives, so both peers' receive-idle timers (300 s) tore down any
  healthy-but-quiet conversation. The transport now sends an encrypted
  keep-alive ping every 120 s (consumed silently on receipt, sharing the
  replay-protected sequence space). Regression-tested with shrunken test
  windows.
- **Received files now land in your real Downloads folder.** The default
  download directory was the *relative* path `Downloads`, resolved against
  the process working directory — files were saved next to wherever the app
  was launched from (or failed where that wasn't writable). The default now
  resolves the OS Downloads folder, the temp-dir default moved under the OS
  temp dir, and configs saved by older builds are upgraded on load.
- **Honest error after a peer disconnects.** Sending a message in an
  established conversation whose session dropped showed "Connecting... please
  wait" and silently dropped the message; it now says the message was not
  delivered because the peer is disconnected.
- **v1.12.0 release: desktop installers failed to build** — tauri-action
  invokes `npm run tauri build`, and `package.json` had no `tauri` script.
  The four classic binaries published fine; the installers ship with the next
  release.

## [1.12.0] - 2026-07-05

### Added

- **Community file sharing in the desktop app.** Share a file into a channel
  or DM (paperclip button) and download files others shared (click a file
  message → native save dialog). This wires up the client half of the Party
  file feature that had a complete server but no client: `PartyManager`
  gained `send_file` / `send_file_dm` (optimistic append + inline upload,
  size-checked against the 4 MiB `MAX_INLINE_FILE_BYTES`) and
  `request_download` (correlates the async `FileData` response by content
  hash); the bridge added the matching commands. Downloads remain
  access-checked server-side.
- **Community file sharing from the TUI.** `:party-send-file <path>` shares
  into the current channel and `:party-download <name|hash>` saves a shared
  file into the download folder; downloads never overwrite existing files
  (`name (2).ext`).
- **Community lifecycle in the desktop app.** Joined communities are
  remembered across restarts (`parties.json` — address, username, server
  name; never the password) and offered as one-click rejoin cards; you can
  leave a community (with a confirm step), join more than one (a `+` tab in
  the switcher), and recover from a lost connection via a Rejoin / Remove
  banner. Rejoining replaces the old entry (deduplicated by address).
- **Community server identity pinning (TOFU).** The first join pins the
  server's fingerprint; a later join to the same address presenting a
  different identity is refused with a clear security warning. Leaving a
  community clears its pin (the documented way to accept a legitimately
  redeployed server).
- **Unread badges in the desktop app** — for conversations (list + Chats
  rail) and for Communities (channels, DM threads, switcher, rail icon),
  including messages that arrive while another tab is open. Pre-existing
  history is never counted as unread. The Communities rail label is now
  "Communities" everywhere (was mixed "Parties"/"Party").
- **Real settings in the desktop app.** The Settings pane exposes the
  settings the runtime actually honors: desktop notifications,
  typing-indicator privacy, auto-host on startup with a configurable
  listening port, and the download folder (native picker). Changes save
  immediately into the encrypted history file. The bridge honors auto-host
  on unlock, like the egui/TUI apps.
- **Live file-transfer progress in the desktop app.** In-flight sends and
  receives show a progress bar (filename, live percentage) above the
  composer, and failures surface their reason inline (new `list_transfers`
  bridge command).
- **A real server CLI.** `messenger-server` takes `--name`, `--port`,
  `--password`, and `--data-dir` (with `--help`/`--version`), so hosting a
  community no longer requires environment variables, the display name is
  configurable (was hardcoded), and the port is no longer fixed at 12345.
  The old `PARTY_*` environment variables still work as fallbacks; hosting
  is documented in the user guide.
- **Desktop installers in releases.** Tagged releases build and attach the
  Tauri app's native installers (Windows MSI + NSIS, macOS DMGs for Intel and
  Apple Silicon, Linux deb/AppImage) alongside the classic egui binaries. The
  Tauri CLI is a devDependency (`npx tauri dev` works on a fresh clone), and
  the bundle version tracks the workspace version.

### Security

- **Community file names are sanitized server-side.** A member-chosen name
  like `..\..\Startup\evil.exe` is reduced to a safe filename at upload (the
  single choke point for channel and DM files), so no client can be handed a
  name that escapes its download directory. P2P transfers already had this at
  protocol decode; TUI downloads re-sanitize on save (defense in depth).
- **Party input length caps.** The server bounds member usernames (≤ 32
  chars), channel names (≤ 64 chars), and channel/DM text (≤ 64 KiB, matching
  the P2P transport cap) instead of accepting any string up to the 8 MiB
  packet limit. The desktop UI mirrors the caps for immediate feedback; the
  server remains authoritative.

### Performance

- **Desktop app bundle cut by 70%** (886 KB → 266 KB, gzip 231 KB → 81 KB):
  the icon component's namespace import defeated tree-shaking and shipped the
  entire lucide icon library (~1500 icons) for the ~45 actually used.
- **Long threads render a bounded window.** Chats and community threads mount
  only the most recent 150 messages ("Show earlier messages" widens the
  window), so a multi-thousand-message history no longer re-renders thousands
  of nodes on every poll tick.

### Documentation

- Brought the docs back in sync with the code: the four-crate workspace, the
  shipped Tauri + React desktop app (the plan docs still described an
  unshipped SolidJS rewrite), automatic session-key rotation and text
  chunking in the protocol reference, mDNS LAN discovery, Party file download
  access control, corrected pre-workspace `src/` paths, and the current test
  count. Added a webview/IPC/CSP section to `SECURITY.md`, Party-operator and
  desktop surfaces to `THREAT_MODEL.md`, and a 2026 findings entry to
  `docs/AUDITS.md`.

## [1.11.1] - 2026-06-29

### Fixed

- **Release pipeline produces binaries again.** The `v1.11.0` tag shipped
  with a stale `Cargo.lock`, so every platform job failed at
  `cargo build --locked` and no installers/archives were attached. The
  lockfile is now kept in sync with the workspace version.

### Dependencies

- Rolled up the outstanding Dependabot updates: the grouped `rust-minor`
  updates, `rfd` 0.14 → 0.17, `rusqlite` 0.32 → 0.40, `mdns-sd` 0.11 → 0.20,
  `emojis` 0.6 → 0.9, and the desktop frontend's `react`/`react-dom` 18 → 19,
  `vite` 6 → 8, `@vitejs/plugin-react` 4 → 6, and `lucide-react`.

## [1.11.0] - 2026-06-29

### Added

- **File sharing in Party servers (Phase 2, slice 1).** Members can share
  files (up to 4 MiB inline) in channels and direct messages. The server
  stores each file once, content-addressed by SHA-256 and reference-counted,
  with bytes on disk and metadata in the SQLite store; a file appears in
  history like a message and can be fetched by hash. Larger-file chunking and
  the Drive UI are still to come.

### Changed

- **TUI command polish.** `:help <command>` opens focused command help, the
  Party channel command is canonicalized as `:party-create-channel` (old
  spelling kept as an alias), bare IPv6 connect targets are no longer
  misparsed as `host:port`, and `--tui --connect-relay` reports a missing
  `--relay-token` instead of silently doing nothing.

## [1.10.1] - 2026-06-28

### Changed

- **Party server durability moved to embedded SQLite.** The server mirrors
  its state (members, channels, message + DM history) to a `party.db`
  database under the operator's data dir, writing each change incrementally
  instead of rewriting a whole JSON snapshot on every message. An existing
  `party_state.json` snapshot is imported once on first start. No operator
  configuration change; runtime behavior unchanged.

### Fixed

- CI now builds the whole workspace: installs the WebKitGTK system
  dependencies the Tauri crate needs, and applies `rustfmt` to that crate
  (both were missing after it joined the workspace).

## [1.10.0] - 2026-06-28

### Added

- **Tauri 2 desktop app (new `p2pem-desktop` crate).** A native desktop shell
  wrapping a React/Vite web UI (`desktop/src/`), driving the same
  `ChatManager` core as the egui/TUI front-ends through a `#[tauri::command]`
  bridge. Includes onboarding, conversations, contacts, invite
  import/export, fingerprint verification with the safety-color grid, a
  relays pane, settings, and toasts. Run with `cd desktop && npx tauri dev`.
- **Conversation model.** Every `Chat` carries `kind: ChatKind`
  (`Dm`/`Group`/`Channel`) and `transport: Transport`
  (`Direct`/`Relay`/`Server`), both `#[serde(default)]` for back-compat with
  existing history files; front-ends use them for badges.
- **Party server-routed direct messages (DMs)**, routed and persisted by the
  hub; surfaced in the GUI Party window and the TUI.
- **Party channel creation and management** from the client.

### Changed

- **The workspace now has four members** — `core`, `client`, `server`, and
  `desktop/src-tauri`. Bare `cargo` commands still target the client.
- Consolidated the planning/spec docs into a single canonical platform spec
  and refreshed architecture, protocol, README, and contributor guides.

## [1.9.0] - 2026-06-01

### Added

- **Party server (new `messenger-server` binary).** A self-hosted, multi-user
  server (the "Administered" trust tier): join with an address + optional
  password + a username — no port-forwarding required. Members appear in a
  directory with presence, chat in channels with live broadcast, and the
  server stores history so offline members catch up on reconnect. The
  encrypted, authenticated transport reuses the Protocol v3 handshake (the
  server has its own TOFU-verified identity), with durable state and a stable
  server identity across restarts.
- **Party client UI** in the GUI (join form, server/channel/member lists,
  message view, post box) and the TUI (`:party-connect`, `:party-post`,
  `:party-status`).
- **P2P connection password + conversation lock.** Hosts can require an
  optional shared password (verified inside the encrypted v3 tunnel, after
  identity verification, with a constant-time comparison) and can lock a
  conversation to refuse new connections. GUI (Host/Connect dialogs + a
  menu-bar lock toggle) and TUI (`:connection-password`, `:lock`).
- **TUI overhaul**: a typed command language exposing every action
  (connections, contacts, invites, file send, settings, identity,
  diagnostics) with live autocomplete; modal overlays for fingerprint
  verification, password unlock/setup, contacts, settings, identity (with
  the safety-color grid), transfers, and help; plus auto-scrolling,
  cursor-aware editing, command history, toasts, unread/typing indicators,
  and graceful encrypted-history save on a timer and on exit.

### Changed

- **Workspace restructure.** The single crate became a three-crate workspace
  — `core` (crypto, protocol, identity, transport, shared types), `client`
  (the GUI/TUI app), `server` — so client and server share `core`. No
  behavior change; the v3 handshake was extracted into a reusable form so
  P2P sessions and the Party server run the exact same audited code.
- Test coverage expanded substantially (250+ workspace tests), including
  end-to-end session, relay, and Party server tests, full protocol
  round-trip/symmetry coverage, and the connection-password gate.
- Added structured GitHub issue forms and a pull request template.

### Fixed

- The TUI could not complete a default handshake (it never surfaced
  fingerprint verification) and never persisted chat history; both fixed.
- The TUI no longer registers each keystroke twice on Windows (acts on
  key-press only, not key-release).
- `ChatManager::rename_chat` truncated titles by bytes and could panic on a
  multi-byte/emoji boundary; it now truncates by characters.
- Hardened HKDF session-key derivation to use explicit zero-initialized
  output buffers; prevented AES-GCM nonce-counter wraparound (the transport
  fails closed instead of risking nonce reuse); rejected malformed legacy
  `EPHEMERAL_KEY:` payloads before allocation.
- Full data wipe and Windows uninstall cleanup now actually remove the saved
  identity, encrypted history, diagnostics, and password-protected state.

## [1.8.1] - 2026-04-22

### Fixed

- Restored `cargo clippy --all-targets -- -D warnings` by removing the GUI/TUI
  lint regressions blocking CI.
- Reworked the release workflow to use idempotent
  `gh release create/upload --clobber` steps, so rerunning a tag no longer
  fails on an existing release.
- Locked macOS release builds to `Cargo.lock`; kept separate Intel and Apple
  Silicon DMGs.
- Synced shipped version metadata and README packaging claims with the
  automated release behavior; added a proper onboarding tutorial and
  refreshed the user, developer, security, protocol, and audit docs.

## [1.8.0] - 2026-04-22

### Added

- **Automated packaging & distribution.** A GitHub Actions release workflow
  builds Windows (`Inno Setup` installer), macOS (proper `Messenger.app`
  bundles with `Info.plist`, `.dmg` images for Intel and Apple Silicon), and
  Linux (tarball) artifacts, then creates the GitHub Release and uploads
  everything on each version tag.
- **Signed invite links (v2).** Invites are now signed with RSA-PSS-SHA256
  over the full payload (name, address, fingerprint, public key, timestamp,
  nonce, version), so tampering — including fingerprint-swap attacks — breaks
  verification. URL-safe base64 (RFC 4648); v1 unsigned invites still parse
  with a deprecation warning. Format documented in the protocol reference.
- **Automatic session key rotation.** The session key rotates every
  100 messages or 5 minutes (whichever first) via a new `Rekey` protocol
  message: an HKDF-SHA256 derivation over a fresh random nonce, resolved
  transparently at the protocol layer (never surfaced to the app), with
  sequence validation and simultaneous-rekey resolution. Overhead is
  negligible (~0.03 ms per operation).
- **Command-driven TUI shell** with a command palette and status line
  (`:host`, `:connect`, `:disconnect`, `:rename`, `:help`, `:quit`) and
  better rendering on small terminals.
- Diagnostics bundle export and on-disk panic logs for support and crash
  triage.

### Changed

- History format advanced to `1.1` (with `1.0` load compatibility); periodic
  GUI autosave moved off the hot UI path into a background task; repository
  metadata synced to `v1.8.0`; test keys/nonces replaced with `OsRng`-random
  values and magic numbers replaced with named constants
  (`AES_NONCE_SIZE`, `AES_GCM_TAG_SIZE`).

### Performance

- Enabled LTO with `codegen-units = 1`, symbol stripping, and panic-abort for
  release builds; optimized CI caching (up to 60% faster subsequent builds).

### Security

- Fixed handshake signature negotiation so the runtime truthfully advertises
  and accepts only RSA-PSS identity proofs.
- Bound encrypted identity proofs and transport packets to the handshake
  transcript with AAD.
- Disabled password-removal for persisted identities (encrypted-at-rest is
  enforced, and the GUI reflects it).
- Fixed the destructive local-data reset so it deletes the encrypted history
  and identity files it claims to remove.
- Centralized endpoint parsing (hostnames, IPv4, bracketed IPv6) across the
  app and invite handling.

## [1.7.5] - 2026-02-04

### Fixed

- Refactored the dialog system around an `ActiveDialog` enum, preventing
  multiple dialogs from opening simultaneously and ensuring state reset on
  close; fixed unused-variable warnings in `dialogs.rs`.

### Documentation

- Merged the compatibility audit into `README.md` (System Requirements) and
  the security audit into `SECURITY.md` (Audit History); roadmap updated with
  planned pure-Rust mDNS and QR scanning.

## [1.7.4] - 2026-02-01

### Changed

- Fixed the local CodeQL script (`run-codeql-local.ps1`) to handle virtual
  drive mounting correctly (removed the redundant copy that failed with
  "Cannot overwrite file with itself").

## [1.7.3] - 2026-01-24

### Security

- **Signature scheme negotiation with Ed25519 support.** Ed25519 identity key
  generation and signing behind a `SignatureScheme` handshake negotiation,
  backward compatible with RSA-2048.
- **Transport-layer replay protection.** Per-session sequence tracking
  validates every incoming message before it is emitted; out-of-order,
  duplicate, and old messages are rejected.

## [1.7.2] - 2026-01-24

### Security

- **AAD support in AES-256-GCM.** `encrypt()`/`decrypt()` accept optional
  Additional Authenticated Data for context binding (backward compatible when
  not provided).
- **Payload size validation verified and strengthened**, with a regression
  test for oversized frame headers (TCP framing already read in bounded
  chunks).
- **CI/CD security pipeline.** `security.yml` with six parallel jobs
  (rustfmt, clippy, tests, cargo-audit, release build, cross-platform) plus
  `deny.toml` for supply-chain auditing.

### Documentation

- New `THREAT_MODEL.md` (threat-actor profiles, attack scenarios with
  mitigations, asset analysis across the attack surfaces, known limits) and
  an expanded `SECURITY.md` with a responsible-disclosure process (severity
  SLAs, 30–90-day coordinated-disclosure embargo).

## [1.7.1] - 2026-01-22

### Security

- Upgraded the `rsa` crate to 0.9.10 to mitigate the "Marvin Attack" timing
  side channel (CVE-2026-21895); remediated CodeQL warnings about hard-coded
  cryptographic values in tests; updated dependencies for upstream security
  fixes.

## [1.7.0] - 2026-01-04

### Fixed

- **Removed the 2 GB file-transfer limit.** Chunking makes a hard-coded cap
  unnecessary; large files can be sent again.

## [1.6.0] - 2026-01-04

### Security

- **Protocol v3: encrypted identity exchange.** Identity proofs are exchanged
  *inside* the encrypted tunnel, so observers can no longer see public keys
  or fingerprints (metadata protection).
- **DoS protection:** packet headers validated before allocation (streaming
  reads), strict handshake timeouts, and per-IP connection rate limiting.
- **Robustness & hygiene:** removed 100+ `unwrap()` calls from critical
  network paths; sensitive keys are now `Zeroize`d.

### Documentation

- `SECURITY.md`, the roadmap, and the protocol reference updated for the new
  posture.

## [1.5.0] - 2025-12-20

### Security

- Replaced hard-coded cryptographic keys in the test suites with securely
  generated random keys (resolving five CodeQL warnings); hardened
  `AesCipher::new` to return a `Result` instead of crashing on an invalid key
  length.

### Fixed

- Rewrote `test_full_handshake` to exercise the production ECDH handshake
  (the old test diverged from the implementation) and fixed a malformed
  payload in `test_file_meta_parsing_robustness` so it actually validates
  input sanitization.

### Changed

- Fixed all clippy warnings; synced `DEVELOPER_GUIDE.md` with the production
  codebase (nonce generation, full `ProtocolMessage` definition).

## [1.4.0] - 2025-12-19

### Added

- **QR code invites.** Generated invite links can be displayed as QR codes
  for easy scanning and contact addition.

### Security

- **Version-downgrade protection:** peers exchange digitally signed protocol
  versions, verified against RSA public keys.
- **Replay protection:** a `seq: u64` on every `ProtocolMessage` variant with
  per-chat `send_seq`/`recv_seq` tracking; invalid or duplicate sequence
  numbers are discarded. Covers text, file, ping, and typing messages.
- **Encrypted chat history at rest:** ChaCha20-Poly1305 with a random nonce
  per save, authenticated against tampering, 0600 permissions on Unix.
- **Counter-based AES-GCM nonces** (`session_id (4) || counter (8)`)
  guarantee uniqueness and eliminate birthday-collision risk.
- Overall assessed risk moved from CRITICAL to MEDIUM: all critical and
  high-priority findings of the era's audit were fixed.

### Fixed

- Rust 2021 compatibility: replaced let-chains with nested `if let`, migrated
  deprecated ChaCha20-Poly1305 and RSA-PSS APIs.

## [1.3.1] - 2025-11-16

### Changed

- Auto-rehost shows a success toast after a listener restarts, and a guard
  prevents multiple concurrent listeners on the same port (with a unit test
  for the placeholder-host detection it relies on).

## [1.3.0] - 2025-11-12

### Fixed

- **Chat creation now syncs to the peer.** Creating a chat from the contacts
  list created it locally but never propagated it, causing "all recipients
  offline" errors. `SessionEvent::NewConnection` now notifies the receiving
  peer, the handshake exchanges chat IDs, and the UI creates the chat locally
  for responsiveness before connecting in the background
  (`connect_to_host`/`connect_to_contact` accept an optional
  `existing_chat_id`).

## [1.2.0] - 2025-10-31

### Added

- **Emoji picker** (32 common emojis), **drag & drop file transfer**,
  **desktop notifications** (configurable), **typing indicators**,
  **auto-save every 30 s**, **per-conversation deletion** (with confirm
  dialog), **keyboard shortcuts** (`Ctrl+Enter` send, `Escape` clear), and
  **connection status indicators**.

### Changed

- Improved chat header, typing feedback, Settings toggles, clickable chat
  rows, and error toasts. New dependencies: `notify-rust`, `emojis`; protocol
  extended with `TypingStart`/`TypingStop`; `Config` gains
  `enable_notifications` and `enable_typing_indicators`.

## [1.1.0] - 2025-10-31

### Security

- **Forward secrecy.** X25519 ECDH with ephemeral per-session keys (discarded
  after use) and HKDF-SHA256 key derivation: past messages stay secure even
  if long-term RSA keys are compromised. Protocol version 2 introduces
  version negotiation against downgrade attacks.

### Changed

- Added `x25519-dalek` and `hkdf`; extended the protocol with `Version` and
  `EphemeralKey` messages; updated the handshake sequence.

## [1.0.2] - 2025-10-23

### Fixed

- **Messages were sent but never appeared on the receiving side:** session
  events were logged but never processed. The UI update loop now polls and
  handles all session events (`Listening`, `Connected`, `MessageReceived`,
  …), with comprehensive tracing through the network layer.

## [1.0.0] - 2025-10-23

### Added

- Complete UI/UX overhaul turning the prototype into a polished app: welcome
  screen, settings panel (download folder, limits), multiline input, colorful
  avatars, smart timestamps, smart send button, tooltips, consistent layout.

### Changed

- Consolidated documentation; fixed assorted borrow-checker issues and
  warnings.

## [0.9.0] - Initial version (undated, pre-tagging)

- Basic chat functionality, end-to-end encryption (RSA + AES-GCM), file
  transfer, a simple GUI, and message history persistence.

[Unreleased]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.18.0...HEAD
[1.18.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.17.0...v1.18.0
[1.17.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.16.2...v1.17.0
[1.16.2]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.16.1...v1.16.2
[1.16.1]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.16.0...v1.16.1
[1.16.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.15.0...v1.16.0
[1.15.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.14.0...v1.15.0
[1.14.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.13.0...v1.14.0
[1.13.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.12.1...v1.13.0
[1.12.1]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.12.0...v1.12.1
[1.12.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.11.1...v1.12.0
[1.11.1]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.11.0...v1.11.1
[1.11.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.9.0...v1.11.0
[1.9.0]: https://github.com/fibo3090-code/secure-p2p-chat/compare/v1.8.1...v1.9.0
