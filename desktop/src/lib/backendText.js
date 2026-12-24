// Messages that come from the Rust side (toasts, command errors) are English
// sentences built with format!. The interface is translated, so a French user
// saw "Connection error: Network receive error: early eof" next to French text.
// This maps the ones a user actually meets to translated, human sentences, and
// drops the ones that only repeat what the screen already shows.
//
// Matching is on the backend's wording, so a reworded Rust string falls through
// to `humanizeOsError` (still readable, just English): a missed translation, never
// a lost message. `backendText.test.js` pins each pattern to the Rust text.
import { t, N_ } from "../i18n/index.js";
import { localizeSizes } from "./size.js";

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

// [pattern, translated template, names of the captured groups]
const MESSAGES = [
  [/^Connection error: (.+)$/s, N_("Connection failed: {reason}"), ["reason"], { reason: humanizeOsError }],
  [/^Accepting new peers, but could not listen on port (\d+): (.+)$/s, N_("Accepting new peers again, but listening on port {port} failed: {reason}"), ["port", "reason"], { reason: humanizeOsError }],
  [/^Could not listen on port (\d+)(?:: (.+))?\.?$/s, N_("Could not listen on port {port}: {reason}"), ["port", "reason"], { reason: humanizeOsError }],
  [/^Stopped hosting — (.+)$/s, N_("Stopped listening: {reason}"), ["reason"], { reason: (r) => translateKnown(r) ?? humanizeOsError(r) }],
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
  [/^Incoming file: (.+) \(([^()]+)\) — accept or decline it in the conversation$/, N_("Incoming file: {file} ({size}) — accept or decline it in the conversation"), ["file", "size"], { size: localizeSizes }],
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
      const v = m[i + 1] ?? "";
      vars[n] = transform[n] ? transform[n](v) : v;
    });
    return t(template, vars);
  }
  return undefined;
}
