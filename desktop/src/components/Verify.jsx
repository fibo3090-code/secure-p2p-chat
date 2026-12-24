// Fingerprint (TOFU) verification — colored safety grid + the hex code, with
// accept/reject. Driven by the bridge's `fingerprint-request` event.
import { useState, useEffect, useRef } from "react";
import { Modal, Button } from "./ui.jsx";
import { Icon } from "../lib/Icon.jsx";
import { SafetyGrid } from "./SafetyGrid.jsx";
import { api, friendlyError, normalizeTransport } from "../lib/bridge.js";
import { useT } from "../i18n/I18n.jsx";
import { t } from "../i18n/index.js";
function group(fp) {
  return (fp || "").replace(/(.{4})/g, "$1 ").trim();
}

// The safety code, laid out for reading aloud: digits in two groups, emoji
// apart. A screen reader gets the digits one by one rather than "four hundred
// and eighteen", which is not how two people compare a code.
function SasCode({ sas }) {
  const [digits, emoji] = splitSas(sas);
  const spokenDigits = digits.replace(/[\s-]/g, "").split("").join(" ");
  const spoken = emoji ? t("{digits}, then {emoji}", { digits: spokenDigits, emoji }) : spokenDigits;
  return (
    <div className="verify-sas" role="img" aria-label={t("Safety code: {code}", { code: spoken })}>
      <span className="verify-sas-digits" aria-hidden="true">{digits}</span>
      {emoji && <span className="verify-sas-emoji" aria-hidden="true">{emoji}</span>}
    </div>
  );
}

// Digits (with the spaces or hyphens between them) first, emoji after. The
// backend writes "31-85-18 🐼 🍎 🐻"; stopping at the first hyphen showed
// "31 │ -85-18 🐼…" and read the code aloud as "3 1, then -85-18". A single
// linear scan rather than a backtracking pattern.
export function splitSas(sas) {
  const s = String(sas || "");
  let i = 0;
  while (i < s.length && /[\d\s-]/.test(s[i])) i++;
  return i === 0 ? [s, ""] : [s.slice(0, i).trim(), s.slice(i).trim()];
}

// A host sees a caller as "203.0.113.7:51234" (an ephemeral port), which is not
// a name to "read this aloud with".
export function looksLikeAddress(name) {
  const s = String(name || "");
  return /^(relay:|p2p:)/.test(s) || /^\[?[0-9a-f:.]+\]?:\d+$/i.test(s);
}

// Fingerprints compared as the same 64 hex characters, whatever spacing or
// case either side used.
const normFp = (fp) => String(fp || "").replace(/\s+/g, "").toLowerCase();

// Why the backend says this prompt is not an ordinary first use (the bridge's
// `warning`, CRYPTO-04), or null. Unknown kinds still warn: a newer backend
// that adds a reason must not have it rendered as a first contact by an older
// dialog.
export function warningText(warning) {
  if (!warning) return null;
  const short = (fp) => (fp || "").slice(0, 16);
  switch (warning.kind) {
    case "invite_mismatch":
      return t("This is not the key in {contact}'s invite (expected {expected}…). Someone may be intercepting the connection.",
        { contact: warning.contact, expected: short(warning.expected) });
    case "key_changed":
      return t("This conversation's key has changed (was {previous}…). It may be a new device — or someone intercepting the connection.",
        { previous: short(warning.previous) }) +
        (warning.repoints
          ? " " + t("It is not the key in {contact}'s invite either: trusting it replaces the key saved for {contact}.", { contact: warning.repoints })
          : "");
    case "contact_address_mismatch":
      return t("This connection comes from {contact}'s address, but it is not their key (expected {expected}…). It may be their new device — or someone intercepting them. Trusting it does not change the key saved for {contact}.",
        { contact: warning.contact, expected: short(warning.expected) });
    default:
      return t("This is not the key this peer was expected to present.");
  }
}

function subtitle(changed, warning, noCode, unknown, first) {
  if (changed) return t("This could be a new device — or someone intercepting");
  if (warning) return t("Unexpected key — do not trust it unless the codes match");
  if (noCode) return t("No safety code — compare the full fingerprint");
  if (unknown) return t("Couldn't check this conversation's history");
  return t("Check it's really {name}", { name: first });
}

function trustLabel(busy, alarm, noCode) {
  if (busy) return t("Working…");
  if (noCode) return t("Fingerprints match — trust");
  return alarm ? t("Codes match — trust this new key") : t("Codes match — trust");
}

const LOOKUP_TIMEOUT_MS = 400;

export function Verify({ req, onClose }) {
  // Re-render on a language change; the helpers above read the module's `t`.
  const { t } = useT();
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const [name, setName] = useState("");
  // The component stays mounted (returns null when req is falsy), so clear any
  // stale error when a new request arrives — a security-sensitive dialog must
  // not show a previous request's failure before the user acts.
  useEffect(() => { setErr(""); setName(""); }, [req?.chat_id]);
  // What we already know about this conversation: a fingerprint stored from an
  // earlier verification (so a *different* one now means the key changed), and
  // how the bytes are travelling. A key change must not read as "first
  // connection" — it is the prompt where the user most needs to slow down.
  const [known, setKnown] = useState(null);
  // Until the lookup settles, "trust" stays disabled: a changed-key warning
  // must never appear under a cursor already on the button. Bounded, so a hung
  // call cannot trap the user in an unanswerable prompt.
  const [settled, setSettled] = useState(false);
  // The lookup failed, timed out or found nothing: what this conversation
  // trusted before is *unknown*, which is not the same as "first use". Read
  // as first use, an incoming peer (whose lookup used to fail every time)
  // was shown the calm first-contact dialog even when its key had changed.
  const [unknownHistory, setUnknownHistory] = useState(false);
  const rejectRef = useRef(null);
  useEffect(() => {
    setKnown(null);
    setSettled(false);
    setUnknownHistory(false);
    if (!req?.chat_id) { setSettled(true); return undefined; }
    let live = true;
    let found = false;
    const done = () => {
      if (!live) return;
      setSettled(true);
      if (!found) setUnknownHistory(true);
    };
    const timer = setTimeout(done, LOOKUP_TIMEOUT_MS);
    api.getConversation(req.chat_id)
      .then((chat) => {
        if (!live || !chat) return;
        found = true;
        setUnknownHistory(false);
        setKnown({
          fingerprint: chat.peer_fingerprint || null,
          // The Rust enum serialises as "Direct"/"Relay"; compare normalised.
          transport: chat.transport ? normalizeTransport(chat.transport) : null,
        });
      })
      .catch(() => {})
      .finally(done);
    return () => { live = false; clearTimeout(timer); };
  }, [req?.chat_id]);
  const changed = !!(known?.fingerprint && req?.fingerprint &&
    normFp(known.fingerprint) !== normFp(req.fingerprint));
  // The backend's own verdict (CRYPTO-04): set when the key is not the one in
  // the dialled contact's invite, or when the conversation's key changed. It
  // is authoritative and needs no lookup, so it leads whenever it is present.
  const warning = warningText(req?.warning);
  const unknown = unknownHistory && !warning && !changed;
  // The backend withholds the code when the handshake could not make it
  // trustworthy: an old peer, or someone on the path claiming to be one.
  const noCode = !!req && !req.sas;
  // Either way the user is being asked to trust a key that contradicts what
  // they had, or that cannot be checked against it: trusting must be
  // deliberate.
  const alarm = changed || !!warning || unknown || noCode;
  // The lookup resolves after the dialog opened, so focus moves when the
  // changed-key state is known, not only on mount.
  useEffect(() => { if (alarm) rejectRef.current?.focus(); }, [alarm]);
  if (!req) return null;
  const anonymous = looksLikeAddress(req.peer_name);
  const first = anonymous ? t("the other person") : req.peer_name.split(" ")[0];
  const askName = !alarm && settled && !known?.fingerprint;
  const route = known?.transport === "relay" ? t("Via relay — the relay can't read this conversation")
    : known?.transport === "server" ? t("Via a community server")
      : known?.transport === "direct" ? t("Direct connection") : null;
  async function rejectAndBlock() {
    if (busy) return;
    setBusy(true);
    setErr("");
    try { await api.rejectAndBlock(req.chat_id); onClose(); }
    catch (e) { setErr(friendlyError(e)); }
    finally { setBusy(false); }
  }
  async function decide(accept) {
    if (busy) return;
    setBusy(true);
    setErr("");
    // Only dismiss on success. The Rust side clears the pending prompt only when
    // the command succeeds, so on failure we keep the modal open to retry.
    try {
      await api.confirmFingerprint(req.chat_id, accept);
      // Names travel only in invite links, so a peer who dialled in would
      // stay "Peer 8de3…" or "203.0.113.7:51234" forever without this.
      if (accept && name.trim()) await api.renameChat(req.chat_id, name.trim()).catch(() => {});
      onClose();
    } catch (e) {
      setErr(friendlyError(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    // Not dismissable: a live session is waiting on this answer. Escape or a
    // click outside used to clear the prompt without answering, leaving the peer
    // hanging with no explanation and the prompt reappearing on the next poll,
    // which reads as a bug. The only ways out are Verify and Reject.
    <Modal open={!!req} onClose={onClose} width={440}
      title={changed ? t("{name}'s safety code changed", { name: first })
        : anonymous ? t("Verify a new connection") : t("Verify {name}", { name: req.peer_name })}
      icon={alarm ? "alert" : "fingerprint"} tone={alarm ? "warn" : undefined}
      dismissable={false}
      sub={anonymous && !alarm ? t("From {address}", { address: req.peer_name }) : subtitle(changed, warning, noCode, unknown, first)}>
      <div className="verify-body">
        {/* One warning, never two: the backend's verdict when it gave one
            (it covers both a changed key and an invite mismatch), otherwise
            what the conversation lookup found. */}
        {warning ? (
          <div className="verify-changed" role="alert">
            {warning} {noCode ? t("Reject unless the fingerprints match exactly.") : t("Reject unless the codes match exactly.")}
          </div>
        ) : changed ? (
          <div className="verify-changed" role="alert">
            {t("You verified {name} before, and this is a different key. Only trust it if {name} tells you — by voice or in person — that they reinstalled or changed devices.", { name: first })}
          </div>
        ) : unknown && !noCode && (
          <div className="verify-changed" role="status">
            {t("This app couldn't check whether you have talked to {name} before, so don't assume this is a first connection. Trust it only if the codes match exactly.", { name: first })}
          </div>
        )}
        {/* The route reassures; on an unexpected key it is the wrong moment to. */}
        {route && !alarm && <div className="verify-route">{route}</div>}
        {req.sas ? (
          <>
            {/* Primary check: the short authentication string. Both peers see
                the SAME code; an interposed MITM makes the two ends differ.
                Reading it aloud is far less error-prone than a 64-char hex
                compare, so it leads and the grid/hex become the backstop. */}
            <div className="verify-sas-label">{t("Read this aloud with {name}:", { name: first })}</div>
            <SasCode sas={req.sas} />
            <div className="verify-hint">
              {t("It must match on both screens. If the codes differ, someone may be intercepting the connection — reject it.")}
            </div>
            <details className="verify-advanced">
              <summary>{t("Full fingerprint (advanced)")}</summary>
              <SafetyGrid fingerprint={req.fingerprint} n={8} cell={28} />
              <div className="verify-code">{group(req.fingerprint)}</div>
            </details>
          </>
        ) : (
          <>
            <div className="verify-changed" role="alert">
              {t("There is no safety code for this connection: {name} uses an old version of the app, or someone on the network is pretending so.", { name: first })}
            </div>
            <SafetyGrid fingerprint={req.fingerprint} n={8} cell={28} />
            <div className="verify-code">{group(req.fingerprint)}</div>
            <div className="verify-hint">
              {t("On a call or in person, ask {name} to read the whole fingerprint shown in their settings. Trust it only if every character matches, and ask them to update the app.", { name: first })}
            </div>
          </>
        )}
        {askName && (
          <label className="verify-name">
            <span>{t("Their name (optional)")}</span>
            <input className="input" value={name} maxLength={50} placeholder={anonymous ? t("e.g. Sam") : req.peer_name}
              onChange={(e) => setName(e.target.value)} />
          </label>
        )}
        {err && <div className="onb-err"><Icon name="alert" size={13} /> {err}</div>}
        {/* Both outcomes are real choices, so neither is an afterthought —
            rejecting a connection you could not verify is the correct action,
            not an edge case. Reject is the tinted danger button rather than a
            solid red one: two full-strength buttons side by side read as an
            alarm, and nothing here is wrong yet. */}
        <div className="verify-actions">
          {/* On a changed key, trusting must be deliberate: equal weight, and
              the default focus on Reject so Enter never accepts out of habit. */}
          <Button ref={rejectRef} variant="danger-ghost" icon="x" disabled={busy}
            onClick={() => decide(false)}>{t("Reject")}</Button>
          <Button variant={alarm ? "ghost" : "primary"} icon="shieldCheck" disabled={busy || !settled}
            onClick={() => decide(true)}>
            {trustLabel(busy, alarm, noCode)}
          </Button>
        </div>
        {/* A refusal on its own let the same caller ring again at once, as
            often as they liked. */}
        <button className="verify-dismiss" disabled={busy} onClick={rejectAndBlock}>
          {t("Reject and block — don't let them ask again")}
        </button>
        {/* Escape hatch, shown only after a failed decision. The dialog is
            otherwise undismissable so a pending prompt can't be waved away by
            accident — but if the session has gone (the usual reason confirming
            fails) the user must not be trapped in a dialog that can never
            succeed. Nothing is trusted by closing it. */}
        {err && (
          <button className="verify-dismiss" onClick={onClose}>
            {t("The connection seems to be gone — close without trusting")}
          </button>
        )}
      </div>
    </Modal>
  );
}
