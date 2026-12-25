// Messages that come from the Rust side (toasts, command errors) are English
// sentences built with format!. The interface is translated, so a French user
// saw "Connection error: Network receive error: early eof" next to French text.
// This maps the ones a user actually meets to translated, human sentences, and
// drops the ones that only repeat what the screen already shows.
//
// Matching is on the backend's wording, so a reworded Rust string falls through
// to `humanizeOsError` (still readable, just English): a missed translation, never
// a lost message. `scripts/backend-text-coverage.js` reads the Rust source and
// fails on a sentence with no entry here, so a new or reworded one is noticed.
import { t, N_ } from "../i18n/index.js";
import { fmtBytes, localizeSize } from "./format.js";

// Toasts the UI already says in its own words, at the moment it happens:
// the frontend toasts "Connecting to…", the listening state is in the sidebar,
// the delete and stop actions confirm themselves, and the safety-code dialog
// is its own announcement. Shown twice (once in English) they were noise.
const REDUNDANT = [
  /^Connecting to .+$/,
  /^Listening on port \d+$/,
  /^Chat deleted$/,
  /^Stopped hosting$/,
  /^Fingerprint verification required( \(\d+ waiting\))?$/,
  /^Connection established!$/,
  // The file card says it: "Sent" until they save it, then "Delivered". A
  // "File sent" toast while they had not even accepted it read as delivered.
  /^File sent: .+$/,
];

// The cause inside a connection error, in words a person can act on.
const CAUSES = [
  [/Connection refused/i, N_("nobody is listening at that address. Check it, or ask them to start listening.")],
  [/early eof|Connection reset|Broken pipe|Connection aborted/i, N_("the other side closed the connection.")],
  [/too old to connect securely/i, N_("the other side's app is too old (1.16 or earlier). It must be updated.")],
  [/runs an older version that asks for the connection password/i, N_("the other side's app is too old to check the connection password safely. It must be updated.")],
  [/Fingerprint rejected/i, N_("you refused their safety code.")],
  [/Unknown relay token/i, N_("that relay code is not in use: it was mistyped, or the other person stopped waiting. Ask them for a new one.")],
  [/relay host left while waiting|Relay host is no longer available/i, N_("the other person stopped waiting on the relay. Ask them for a new code.")],
  [/^connection (lost|error)$/i, N_("connection lost")],
  [/^blocked this contact$/i, N_("you blocked this person")],
  [/^conversation deleted$/i, N_("conversation deleted")],
  [/timed out|timeout/i, N_("no answer in time. They may be offline, or a firewall is in the way.")],
  [/No route to host|Network is unreachable|Host is unreachable/i, N_("that address cannot be reached from this network.")],
  [/failed to lookup address|Name or service not known|nodename nor servname|No such host/i, N_("that name could not be found. Check the address.")],
  [/Address already in use|address in use|os error 98|os error 10048/i, N_("that port is already used by another program (or another copy of this app). Pick another port in New connection › Host; it is remembered for next time.")],
  [/you are banned from this server/i, N_("you are banned from it.")],
  [/an admin removed you from this server/i, N_("an admin removed you from it.")],
  [/username already taken/i, N_("that username is taken, or too easy to confuse with someone else's.")],
  [/incorrect server password/i, N_("the server password is wrong.")],
  [/Decryption failed/i, N_("a message could not be decrypted, so the connection was closed for safety.")],
];

/** The human reason for a raw error, translated; English with the noise removed otherwise. */
export function humanizeOsError(raw) {
  const s = String(raw || "");
  for (const [re, text] of CAUSES) if (re.test(s)) return t(text);
  return s
    .replace(/^(Connection failed|Network receive error|Network error):\s*/i, "")
    .replace(/\s*\(os error \d+\)/g, "")
    .trim();
}

// Role and channel-kind names as the server writes them.
const WORDS = {
  Guest: N_("guest"), Member: N_("member"), Admin: N_("admin"), Owner: N_("owner"),
  public: N_("public"), private: N_("private"), locked: N_("locked"), announce: N_("announce"),
};
const word = (w) => (WORDS[w] ? t(WORDS[w]) : w);

// A cause nested in another sentence, which may itself be a known one.
const known = (r) => translateKnown(r) ?? humanizeOsError(r);

// [pattern, translated template, names of the captured groups (null: unused)]
const MESSAGES = [
  [/^Connection error: (.+)$/s, N_("Connection failed: {reason}"), ["reason"], { reason: humanizeOsError }],
  [/^Accepting new peers, but could not listen on port (\d+): (.+)$/s, N_("Accepting new peers again, but listening on port {port} failed: {reason}"), ["port", "reason"], { reason: humanizeOsError }],
  [/^Could not listen on port (\d+)(?:: (.+))?\.?$/s, N_("Could not listen on port {port}: {reason}"), ["port", "reason"], { reason: humanizeOsError }],
  [/^Stopped hosting — (.+)$/s, N_("Stopped listening: {reason}"), ["reason"], { reason: known }],
  [/^Already listening on port (\d+)$/, N_("Already listening on port {port}"), ["port"]],
  [/^Connected to (.+)$/, N_("Connected to {address}"), ["address"]],
  [/^Connection lost$/, N_("Connection lost"), []],
  [/^(.+) disconnected — 1 message did not get through and will be sent again when you reconnect$/, N_("{name} disconnected — 1 message did not get through and will be sent again when you reconnect"), ["name"]],
  [/^(.+) disconnected — (\d+) messages did not get through and will be sent again when you reconnect$/, N_("{name} disconnected — {n} messages did not get through and will be sent again when you reconnect"), ["name", "n"]],
  [/^The connection to (.+) ended before they confirmed your safety code$/, N_("The connection to {name} ended before they confirmed your safety code"), ["name"]],
  [/^No confirmation that this file arrived: (.+)$/, N_("No confirmation that this file arrived: {file}"), ["file"]],
  [/^A file waiting for your answer is no longer there: (.+)$/, N_("A file waiting for your answer is no longer there: {file}"), ["file"]],
  [/^The connection dropped while a file was being shared\. Share it again if it is missing from the conversation\.$/, N_("The connection dropped while a file was being shared. Share it again if it is missing from the conversation."), []],
  [/^Connection to (.+) lost$/, N_("Connection to {name} lost"), ["name"]],
  [/^(.+) disconnected$/, N_("{name} disconnected"), ["name"]],
  [/^Wrong password\.?$/, N_("Wrong password."), []],
  [/^Wrong password — nothing was deleted$/, N_("Wrong password — nothing was deleted"), []],
  // Before the bare "Blocked …", which would swallow it ("contact … refused
  // bloqué(e)").
  [/^Blocked contact (.+) tried to connect — refused$/, N_("{name} is blocked and tried to connect — refused"), ["name"]],
  [/^Blocked (.+)$/, N_("Blocked {name}"), ["name"]],
  [/^Unblocked (.+)$/, N_("Unblocked {name}"), ["name"]],
  [/^File sent: (.+)$/, N_("File sent: {file}"), ["file"]],
  [/^File received: (.+)$/, N_("File received: {file}"), ["file"]],
  [/^Receiving file: (.+)$/, N_("Receiving file: {file}"), ["file"]],
  [/^Declined incoming file: (.+)$/, N_("Declined incoming file: {file}"), ["file"]],
  [/^Peer cancelled the file transfer: (.+)$/, N_("They cancelled the file transfer: {file}"), ["file"]],
  [/^File transfer cancelled: (.+)$/, N_("File transfer cancelled: {file}"), ["file"]],
  [/^Sent 1 message written while offline$/, N_("Sent 1 message written while offline"), []],
  [/^Sent (\d+) messages written while offline$/, N_("Sent {n} messages written while offline"), ["n"]],
  [/^SECURITY WARNING: Peer fingerprint has changed!$/, N_("Security warning: this person's key has changed."), []],
  [/^Incoming file: (.+) \(([^()]+)\) — accept or decline it in the conversation$/, N_("Incoming file: {file} ({size}) — accept or decline it in the conversation"), ["file", "size"], { size: localizeSize }],
  [/^Direct connection established \(hole punched\): (.+)$/, N_("Direct connection established: {address}"), ["address"]],
  [/^Connecting via relay (.+)$/, N_("Connecting via relay {relay}"), ["relay"]],
  [/^Waiting for relay peer via (.+)$/, N_("Waiting for the other person via relay {relay}"), ["relay"]],
  [/^File may not have been delivered \((.+)\): (.+)$/s, N_("File may not have been delivered ({reason}): {file}"), ["reason", "file"], { reason: humanizeOsError }],
  [/^File send failed \(could not read the file\): (.+)$/, N_("File send failed (could not read the file): {file}"), ["file"]],
  [/^File transfer interrupted \(the sender started another file\): (.+)$/, N_("File transfer interrupted (the sender started another file): {file}"), ["file"]],
  [/^File transfer interrupted \((.+)\): (.+)$/s, N_("File transfer interrupted ({reason}): {file}"), ["reason", "file"], { reason: humanizeOsError }],
  [/^Already hosting a session(\. Disconnect it before starting relay hosting\.)?$/, N_("Already listening. Stop listening first."), []],
  [/^(.+): reachable from the internet at (.+)$/, N_("{name}: reachable from the internet at {address}"), ["name", "address"]],
  [/^UPnP port mapping failed: .+ \(LAN\/relay still work\)$/, N_("Your router refused to open the port automatically. People on your network, and relays, still work."), []],
  [/^A large incoming message could not be (reconstructed|completed and was discarded)\.$/, N_("A long incoming message arrived incomplete and was discarded."), []],
  [/^Refused a connection: \d+ others are already waiting to be verified$/, N_("Refused a connection: too many people are already waiting to be verified."), []],
  [/^join required$/, N_("You are not a member of this community (yet)."), []],
  [/^Could not save your communities: (.+)$/s, N_("Could not save your communities: {reason}"), ["reason"], { reason: humanizeOsError }],
  [/^the server could not save this change; try again$/, N_("The community could not save this change. Try again."), []],
  [/^incorrect server password$/, N_("The server password is wrong."), []],

  // Conversations and contacts.
  [/^(No such conversation|Chat not found.*|Session should exist but was not found|Not connected: no such conversation\.)$/, N_("This conversation no longer exists."), []],
  [/^(No connection is waiting for that answer|No confirmation channel for chat .+|Failed to send confirmation: .+)$/s, N_("That connection is gone: there is nothing left to answer."), []],
  [/^This conversation has no address to dial — send them your invite link instead$/, N_("There is no address to reach this person. Send them your invite link instead."), []],
  [/^(You blocked this contact — unblock them to connect|.+ is blocked — unblock the contact to reconnect)$/, N_("You blocked this contact. Unblock them to connect."), []],
  [/^You blocked this contact\. Unblock them to write to them\.$/, N_("You blocked this contact. Unblock them to write to them."), []],
  [/^(No candidate addresses to connect to|This contact has no address or relay token to dial\..+)$/s, N_("There is no address to reach this contact. Ask them for a new invite link, or let them connect to you first."), []],
  [/^(Contact not found|No such contact)$/, N_("This contact no longer exists."), []],
  [/^Invalid contact address: (.+)$/s, N_("This address is not valid: {address}"), ["address"]],
  [/^That invite link is your own — share it with someone else instead\.$/, N_("That invite link is your own. Share it with someone else instead."), []],
  [/^This is an unsigned \(old-style\) invite for (.*), who is already in your contacts\..+$/s, N_("{name} is already in your contacts, and an unsigned (old-style) link cannot change an existing contact. Ask them for a new link from an up-to-date app."), ["name"]],
  [/^Verify this person first: their key has not been accepted yet\.$/, N_("Verify this person first: their key has not been accepted yet."), []],
  [/^This conversation has no verified key to block\.$/, N_("Nobody has been verified in this conversation, so there is no one to block."), []],
  [/^A conversation name cannot be empty$/, N_("A conversation needs a name."), []],
  [/^SECURITY WARNING: (.+) answered with a key that is not the one in their invite$/, N_("Security warning: this is not the key in {name}'s invite."), ["name"]],
  [/^SECURITY WARNING: a connection from (.+)'s address presented a key that is not theirs$/, N_("Security warning: a connection from {name}'s address does not have their key."), ["name"]],
  [/^Refused a connection from (.+): their app is too old \(1\.16 or earlier\) and must be updated$/, N_("Refused a connection from {address}: their app is too old (1.16 or earlier) and must be updated"), ["address"]],
  [/^Refused a connection from (.+): wrong connection password$/, N_("Refused a connection from {address}: wrong connection password"), ["address"]],
  [/^Could not reach (.+), trying (.+)…$/, N_("Could not reach {address}, trying {next}…"), ["address", "next"]],
  [/^Could not reach them directly \((.+)\); trying the relay (.+)…$/s, N_("Could not reach them directly; trying the relay {relay}…"), [null, "relay"]],

  // Messages.
  [/^(Message is empty|message is empty|Nothing to send — the message is empty\.)$/, N_("The message is empty."), []],
  [/^(Message is too large to (chunk safely|send .+)|message is too long .+)$/, N_("This message is too long to send."), []],
  [/^Not delivered: the peer is disconnected\..+$/s, N_("Not delivered: they are disconnected. Reconnect, or ask them to, and try again."), []],
  [/^Not connected yet — wait for the connection before sending\.$/, N_("Not connected yet. Wait for the connection before sending."), []],
  [/^Session not found$/, N_("Not connected"), []],
  [/^Not connected — the message will be sent when they reconnect\.$/, N_("Not connected. The message will be sent when they reconnect."), []],
  [/^Too much is already waiting for this peer \((\d+) MiB at most\)\..+$/s, N_("Too much is already waiting for this person ({n} MB at most). Wait until they reconnect."), ["n"]],
  [/^(\d+) messages are already waiting for this peer\..+$/s, N_("{n} messages are already waiting for this person. Wait until they reconnect."), ["n"]],
  [/^That message is not waiting to be sent\.$/, N_("That message is no longer waiting to be sent."), []],
  [/^1 message written before this peer's safety key changed was not sent\..+$/s, N_("1 message written before their safety key changed was not sent. Open the conversation to send or delete it."), []],
  [/^(\d+) message\S* written before this peer's safety key changed \S+ not sent\..+$/s, N_("{n} messages written before their safety key changed were not sent. Open the conversation to send or delete them."), ["n"]],

  // Files.
  [/^(?:Failed to receive file|File transfer error): (.+)$/s, N_("File transfer failed: {reason}"), ["reason"], { reason: known }],
  [/^Declined (.+) automatically: more than (.+) arrived before you accepted it\..+$/s, N_("{file} was declined automatically: more than {size} arrived before you accepted it. Turn on auto-accept, or ask them to send it again once you are ready."), ["file", "size"], { size: localizeSize }],
  [/^Still sending (.+) in this conversation\. Wait for it to finish, or cancel it first\.$/s, N_("Still sending {file} in this conversation. Wait for it to finish, or cancel it first."), ["file"]],
  [/^The previous file is still being flushed to this peer — try again in a moment\.$/, N_("The previous file is still on its way. Try again in a moment."), []],
  [/^Session closed before file metadata was queued$/, N_("The connection closed before the file could be sent."), []],
  [/^File size (\d+) exceeds maximum allowed \((\d+) bytes\)$/, N_("This file is too large: {size}, and the limit is {limit}."), ["size", "limit"], { size: fmtBytes, limit: fmtBytes }],
  [/^File is too large: (\d+) bytes exceeds the (\d+) byte limit$/, N_("This file is too large: {size}, and the limit is {limit}."), ["size", "limit"], { size: fmtBytes, limit: fmtBytes }],
  [/^Another incoming file transfer is already in progress for this chat$/, N_("Another file is already arriving in this conversation."), []],
  [/^(No such transfer|Transfer is not awaiting acceptance)$/, N_("This file is no longer waiting for an answer."), []],
  [/^Selected (path is not a regular file: .+|file has an invalid filename)$/s, N_("This item cannot be sent. Choose an ordinary file."), []],
  [/^(could not find a free filename for .+)$/s, N_("Too many files with this name are already in the download folder."), []],
  [/^(received more data than expected|size mismatch: expected).+$/is, N_("The file arrived damaged and was not kept."), []],
  [/^(No such message|that message no longer exists)$/, N_("This message no longer exists."), []],
  [/^This file's location was not recorded$/, N_("The app did not record where this file was saved."), []],
  [/^File no longer exists on disk: .+$/s, N_("This file has been moved or deleted since."), []],
  [/^Only http\(s\) links can be opened$/, N_("Only web links (http or https) can be opened."), []],
  [/^Could not read (.+?): (.+)$/s, N_("Could not read {file}: {reason}"), ["file", "reason"], { reason: known }],

  // This device: identity, history, data folder.
  [/^(Unlock required|Password setup required)$/, N_("Unlock the app first."), []],
  [/^A password is already set — use Change password instead$/, N_("A password is already set. Use “Change password” in Settings."), []],
  [/^Type \S+ to confirm$/, N_("The confirmation word is not right."), []],
  [/^No identity file to back up yet$/, N_("There is no identity to back up yet."), []],
  [/^Choose somewhere other than the identity file itself for the backup$/, N_("Choose somewhere other than the identity file itself for the backup."), []],
  [/^The backup could not be read back \(.*\); it was not recorded$/s, N_("The backup could not be read back, so do not rely on it. Save it somewhere else."), []],
  [/^Backup failed: (.+)$/s, N_("Backup failed: {reason}"), ["reason"], { reason: known }],
  [/^no data directory$/, N_("The app's data folder could not be found."), []],
  [/^listen port must be between 1 and 65535$/, N_("Port must be a number between 1 and 65535."), []],
  [/^Deleting data failed part-way: (.+)$/s, N_("Not everything could be deleted: {reason}"), ["reason"], { reason: known }],
  [/^Could not open the data folder's lock file: (.+)$/s, N_("The app's data folder cannot be used: {reason}"), ["reason"], { reason: known }],
  [/^P2PEM is already running with the data folder .+$/s, N_("P2PEM is already open. Close the other window first: two copies would overwrite each other's messages."), []],
  [/^An older version of the app started a new history\. Your previous messages were kept at (.+)$/s, N_("An older version of the app started a new history. Your previous messages were kept at {path}"), ["path"]],
  [/^Your message history at .+ could not be read\..+$/s, N_("Your message history could not be read. It has not been changed, and nothing will be saved over it until you choose what to do."), []],
  [/^Your old unencrypted history at (.+) could not be removed\..+$/s, N_("Your old unencrypted history could not be removed. Your messages are still readable in this file, so delete it yourself: {path}"), ["path"]],
  [/^Unsupported history version: .+$/s, N_("The history was written by another version of the app."), []],
  [/^Invalid encrypted history file: too short$/, N_("The history file is incomplete."), []],
  [/^Decryption failed \(wrong password\?\).*$/s, N_("The history file could not be decrypted."), []],
  [/^the history names messages of an unknown conversation$/, N_("The history file is damaged: it lists messages of an unknown conversation."), []],
  [/^part of the history is (?:unreadable|incomplete): .+$/s, N_("Part of the message history is missing or damaged."), []],
  [/^(.+) is missing, but the messages it lists are still in (.+)$/, N_("The history file {file} is missing, but its messages are still in {folder}."), ["file", "folder"]],
  [/^refusing to save: the history on disk could not be loaded .+$/s, N_("Nothing was saved: your message history could not be read, and saving would replace it."), []],
  [/^Could not move the unreadable history aside: (.+)$/s, N_("The unreadable history could not be moved: {reason}"), ["reason"], { reason: known }],
  [/^Could not read your saved communities \(.*Not joining, because .+$/s, N_("Your saved communities could not be read. Joining is blocked, because the fingerprints that protect those connections are stored there."), []],

  // Communities.
  [/^Not sent: (.+)$/s, N_("Not sent: {reason}"), ["reason"], { reason: known }],
  [/^(connection to server is closed|not joined yet)$/, N_("You are not connected to this community."), []],
  [/^Could not reach (.+) within (\d+) seconds$/, N_("Could not reach {address} within {n} seconds."), ["address", "n"]],
  [/^SECURITY: this server's identity is not the one you verified \(expected (.*?)…, got (.*?)…\)\..+$/s, N_("Security: this is not the server you verified (expected {expected}…, got {got}…). Your username and password were not sent. If the operator reinstalled the server, leave this community and join it again to check its new fingerprint. Otherwise, do not go on."), ["expected", "got"]],
  [/^SECURITY: the server's key changed \(expected (.*?)…\)$/, N_("Security: this server's key has changed (expected {expected}…). The app no longer connects to it."), ["expected"]],
  [/^(unknown community|unknown server)$/, N_("This community is no longer in your list."), []],
  [/^file is too large to share here \(max (.+)\)$/, N_("This file is too large for this community ({limit} at most)."), ["limit"], { limit: localizeSize }],
  [/^file is larger than the (.+) limit for this server$/, N_("This file is too large for this community ({limit} at most)."), ["limit"], { limit: localizeSize }],
  [/^file exceeds the (.+) inline limit$/, N_("This file is too large for this community ({limit} at most)."), ["limit"], { limit: localizeSize }],
  [/^(.+) is (.+) — community files are limited to (.+)\.$/, N_("{file} is {size}, and community files are limited to {limit}."), ["file", "size", "limit"], { size: localizeSize, limit: localizeSize }],
  [/^download failed: the connection closed$/, N_("Download failed: the connection closed."), []],
  [/^download timed out after (\d+)s — the community server did not send the file$/, N_("The server did not send the file within {n} seconds."), ["n"]],
  [/^(upload has already been written|no such upload|upload was never written|.+ sent more data than it declared|upload is incomplete — .+ still missing|chunk is too large)$/s, N_("The upload was interrupted. Send the file again."), []],
  [/^the server could not store this file$/, N_("The server could not store this file."), []],
  [/^(that file is not shared (there|here)|unknown file)$/, N_("This file is no longer shared here."), []],
  [/^that file is no longer stored here$/, N_("This file is no longer on the server."), []],
  [/^that file is already shared there$/, N_("This file is already shared there."), []],
  [/^you do not have permission to share this file$/, N_("You are not allowed to share this file."), []],
  [/^you do not have permission to delete this file$/, N_("You are not allowed to delete this file."), []],
  [/^only the member who shared a file, or an admin, may change what it grants$/, N_("Only the person who shared a file, or an admin, can change who may use it."), []],
  [/^you cannot grant a right you do not hold yourself$/, N_("You cannot give a right you do not have yourself."), []],
  [/^you already have (\d+) uploads in progress$/, N_("You already have {n} files on their way. Wait for one to finish."), ["n"]],
  [/^file is empty$/, N_("This file is empty."), []],
  [/^the server is busy receiving other uploads — try again shortly$/, N_("The server is receiving too many files right now. Try again in a moment."), []],
  [/^this would exceed your (.+) file storage allowance \((.+) of it already used\)$/, N_("You do not have enough space left on this server: {used} used of {limit}."), ["limit", "used"], { limit: localizeSize, used: localizeSize }],
  [/^server file storage is full$/, N_("The server has no space left for files."), []],
  [/^recipient is not a member of this server$/, N_("This person is not a member of this community."), []],
  [/^sender is not a member of this server$/, N_("You are not a member of this community (yet)."), []],
  [/^unknown member$/, N_("This member no longer exists."), []],
  [/^your role on this server is read-only$/, N_("Your role on this server is read-only"), []],
  [/^you are sending too fast — wait a moment and try again$/, N_("You are sending too fast. Wait a moment and try again."), []],
  [/^too many failed attempts on this connection — reconnect to try again$/, N_("Too many failed attempts. Reconnect to try again."), []],
  [/^only admins may change roles$/, N_("Only admins can change roles."), []],
  [/^you cannot change your own role$/, N_("You cannot change your own role."), []],
  [/^the owner's role cannot be changed$/, N_("The owner's role cannot be changed."), []],
  [/^a server has exactly one owner$/, N_("A community has exactly one owner."), []],
  [/^(you may only assign roles below your own .+|you cannot change the role of someone at or above your own)$/, N_("You can only manage roles below your own."), []],
  [/^only admins may (remove members|lift a ban|see who is banned)$/, N_("Only admins can remove or ban members."), []],
  [/^you cannot remove yourself$/, N_("You cannot remove yourself."), []],
  [/^you cannot remove someone at or above your own role$/, N_("You can only remove members whose role is below yours."), []],
  [/^that member is not banned$/, N_("This member is not banned."), []],
  [/^you may not delete this message$/, N_("You are not allowed to delete this message."), []],
  [/^that message is already deleted$/, N_("This message is already deleted."), []],
  [/^this message has not reached the server yet$/, N_("This message has not reached the server yet."), []],
  [/^only admins may read the audit log$/, N_("Only admins can read the activity log."), []],
  [/^channel name must not be empty$/, N_("A channel needs a name."), []],
  [/^channel name is too long \(max (\d+) characters\)$/, N_("Channel name must be {n} characters or fewer."), ["n"]],
  [/^channel name contains invisible or text-direction characters$/, N_("This channel name contains invisible characters."), []],
  [/^a channel with that name, or one that looks like it, already exists$/, N_("A channel with that name, or one that looks like it, already exists."), []],
  [/^this server already has the maximum of (\d+) channels$/, N_("This server already has the maximum number of channels ({n})."), ["n"]],
  [/^you have created \d+ channels in the last \d+ seconds — .+$/, N_("You are creating channels too fast. Wait a moment and try again."), []],
  [/^only admins may create a (.+) channel$/, N_("Only admins can create this kind of channel."), []],
  [/^a private channel may have at most (\d+) members$/, N_("A private channel can have {n} members at most."), ["n"]],
  [/^only admins may change channel access$/, N_("Only admins can change who uses a channel."), []],
  [/^only admins may delete channels$/, N_("Only admins can delete channels."), []],
  [/^a server must keep at least one channel$/, N_("A community must keep at least one channel."), []],
  [/^unknown channel$/, N_("This channel no longer exists."), []],

  // The activity log, and the notice confirming an administrator's own action:
  // the server writes one sentence and uses it for both.
  [/^(.+) is now (Guest|Member|Admin|Owner)( \(ownership moved\))?$/, N_("{name} is now {role}"), ["name", "role"], { role: word }],
  [/^created (public|private|locked|announce) channel #(.+)$/, N_("Channel #{name} created ({kind})"), ["kind", "name"], { kind: word }],
  [/^#(.+) is now (public|private|locked|announce)$/, N_("Channel #{name} is now {kind}"), ["name", "kind"], { kind: word }],
  [/^deleted channel #(.+)$/, N_("Channel #{name} deleted"), ["name"]],
  [/^deleted a message from (.+) in #(.+)$/, N_("A message from {name} deleted in #{channel}"), ["name", "channel"]],
  [/^removed (.+)$/, N_("{name} removed"), ["name"]],
  [/^banned (.+)$/, N_("{name} banned"), ["name"]],
  [/^lifted the ban on (.+)$/, N_("Ban on {name} lifted"), ["name"]],
  [/^deleted file (.+)$/, N_("File deleted: {file}"), ["file"]],
  [/^shared (.+) again$/, N_("File shared again: {file}"), ["file"]],
  [/^changed what (.+) grants by default$/, N_("Default rights changed on {file}"), ["file"]],
  [/^changed what (.+) grants (.+)$/, N_("Rights of {name} changed on {file}"), ["file", "name"]],
  [/^(.+) claimed ownership with the owner claim token$/, N_("{name} became the owner with the owner token"), ["name"]],
  [/^(.+) is the owner configured by the operator$/, N_("{name} is the owner, set by the operator"), ["name"]],
  [/^retention removed (\d+) messages and (\d+) file shares$/, N_("Automatic clean-up: {messages} messages and {files} shared files removed"), ["messages", "files"]],
];

/**
 * A backend message as the user should read it: translated when known, `null`
 * when it only repeats what is already on screen.
 */
export function localizeBackend(message) {
  const s = String(message ?? "").trim();
  if (REDUNDANT.some((re) => re.test(s))) return null;
  const known = translateKnown(s);
  if (known !== undefined) return known;
  // Unknown: keep it, minus the OS error codes nobody can act on.
  return s.replace(/\s*\(os error \d+\)/g, "");
}

/** The translation of a known backend sentence, or `undefined`. */
export function translateKnown(message) {
  const s = String(message ?? "").trim();
  for (const [re, template, names, transform = {}] of MESSAGES) {
    const m = s.match(re);
    if (!m) continue;
    const vars = {};
    names.forEach((n, i) => {
      if (!n) return;
      const v = m[i + 1] ?? "";
      vars[n] = transform[n] ? transform[n](v) : v;
    });
    return t(template, vars);
  }
  return undefined;
}
