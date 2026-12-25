// Rename / delete / info dialogs for a conversation.
import { useEffect, useState } from "react";
import { cx, Modal, Button, Input, Avatar } from "./ui.jsx";
import { toast } from "../lib/toast.js";
import { Icon } from "../lib/Icon.jsx";
import { SafetyGrid } from "./SafetyGrid.jsx";
import { useT } from "../i18n/I18n.jsx";
import { N_ } from "../i18n/index.js";

export function RenameDialog({ target, onClose, onSubmit }) {
  const { t } = useT();
  const [name, setName] = useState("");
  // This component is always mounted (App renders it with target=null when
  // closed), so a `useState(target?.name)` initializer only ever ran once —
  // while target was still null. The field opened empty, and on the second
  // open it showed whatever was typed the previous time, for a different
  // conversation. Sync on every open instead.
  const targetId = target ? target.id : null;
  const targetName = target ? target.name || "" : "";
  useEffect(() => {
    if (targetId !== null) setName(targetName);
  }, [targetId, targetName]);
  if (!target) return null;
  return (
    <Modal open onClose={onClose} width={400} title={t("Rename conversation")} icon="edit">
      <div className="creator-pane">
        <Input value={name} autoFocus aria-label={t("Conversation name")} onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && name.trim() && onSubmit(target.id, name.trim())} />
        <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
          <Button variant="ghost" onClick={onClose}>{t("Cancel")}</Button>
          <Button icon="check" disabled={!name.trim()} onClick={() => onSubmit(target.id, name.trim())}>{t("Save")}</Button>
        </div>
      </div>
    </Modal>
  );
}

export function ConfirmDelete({ target, onClose, onConfirm }) {
  const { t, tj } = useT();
  if (!target) return null;
  return (
    <Modal open onClose={onClose} width={400} title={t("Delete conversation")} icon="trash">
      <div className="creator-pane">
        <p className="creator-lead">{tj("Delete {name} and its local history? This can't be undone. The peer is not notified.", { name: <strong>{target.name}</strong> })}</p>
        <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
          <Button variant="ghost" onClick={onClose}>{t("Cancel")}</Button>
          <Button variant="danger" icon="trash" onClick={() => onConfirm(target.id)}>{t("Delete")}</Button>
        </div>
      </div>
    </Modal>
  );
}

export function ConfirmBlock({ target, onClose, onConfirm }) {
  const { t, tj } = useT();
  if (!target) return null;
  return (
    <Modal open onClose={onClose} width={400} title={t("Block this person")} icon="ban">
      <div className="creator-pane">
        <p className="creator-lead">{tj("Block {name}? Their connection is closed now and every later attempt is refused without asking you. The conversation and its history stay. You can unblock them from Contacts.", { name: <strong>{target.name}</strong> })}</p>
        <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
          <Button variant="ghost" onClick={onClose}>{t("Cancel")}</Button>
          <Button variant="danger" icon="ban" onClick={() => onConfirm(target)}>{t("Block")}</Button>
        </div>
      </div>
    </Modal>
  );
}

const STATE_WORDS = { connected: N_("Connected"), hosting: N_("Listening for a peer"), offline: N_("Offline"), connecting: N_("Connecting…") };

const TRANSPORT_LABEL = {
  direct: N_("Direct (peer-to-peer)"),
  relay: N_("Via a relay — it can't read your messages, but it sees both IP addresses and when you talk"),
  server: N_("Server (community)"),
};

export function InfoDialog({ target, onClose, onRename, onDelete, onDisconnect, onSaveContact, onBlock, myFingerprint }) {
  const { t } = useT();
  if (!target) return null;
  const fp = target.fingerprint || "";
  const transport = t(TRANSPORT_LABEL[target.transport] || TRANSPORT_LABEL.direct);
  const accepted = target.trust === "verified" || target.trust === "trusted";
  // Accepted by the auto-trust setting: the key is pinned, but nobody compared
  // anything, and this dialog is the last place that may claim they did.
  const verified = accepted && !target.codeUnchecked;
  const online = target.state === "connected";
  // One place that answers "is this really them?" — the state, what it means,
  // and when the check happens. The chip and the thread note both lead here,
  // so it must never be a bare grid of hex with no verdict.
  const trust = verified
    ? { cls: "is-ok", icon: "shieldCheck", h: t("Verified"),
      p: t("You compared safety codes with {name}. If their key ever changes, you'll be asked to check again before anything is sent.", { name: target.name }) }
    : accepted
      ? { cls: "is-pending", icon: "shieldAlert", h: t("Safety code not compared"),
        p: t("{name}'s key was accepted automatically on the first connection, so nothing proves yet that it is really them. Compare the fingerprints below by voice or in person.", { name: target.name }) }
    : online
      ? { cls: "is-pending", icon: "shieldAlert", h: t("Not verified yet"),
        p: t("This connection hasn't been checked. The next time you connect, you'll both see a six-digit safety code — compare it by voice or in person before trusting it.") }
      : { cls: "is-pending", icon: "shieldAlert", h: t("Not verified yet"),
        p: t("You'll compare a safety code with {name} the next time you connect. Until then, the encryption protects the messages, but nothing proves who is on the other end.", { name: target.name }) };
  return (
    <Modal open onClose={onClose} width={460} title={t("Conversation info")} icon="info">
      <div className="info-body">
        <div className="info-head">
          <Avatar name={target.name} size={64} state={target.state} />
          <div className="info-name">{target.name}</div>
          <div className="info-state">{t(STATE_WORDS[target.state] || STATE_WORDS.offline)}</div>
        </div>
        <div className={cx("trust-panel", trust.cls)}>
          <Icon name={trust.icon} size={18} />
          <div>
            <div className="trust-panel-h">{trust.h}</div>
            <p className="trust-panel-p">{trust.p}</p>
          </div>
        </div>
        <dl className="info-facts">
          <dt>{t("Transport")}</dt><dd>{transport}</dd>
          <dt>{t("Encryption")}</dt><dd>{t("End-to-end · X25519 + AES-256-GCM · forward secrecy")}</dd>
        </dl>
        {!fp && <div className="verify-hint">{t("No fingerprint yet.")}</div>}
        {fp && (
          // Side by side, so a later check is a real comparison: read your
          // fingerprint to them while they read theirs back, or hold the two
          // screens together. A lone grid of their key proved nothing.
          <details className="verify-advanced">
            <summary>{t("Compare fingerprints")}</summary>
            <div className="fp-compare">
              <div className="fp-col">
                <span className="fp-col-h">{target.name}</span>
                <SafetyGrid fingerprint={fp} n={8} cell={18} />
                <code className="verify-code">{fp.replace(/(.{4})/g, "$1 ").trim()}</code>
              </div>
              {myFingerprint && (
                <div className="fp-col">
                  <span className="fp-col-h">{t("You")}</span>
                  <SafetyGrid fingerprint={myFingerprint} n={8} cell={18} />
                  <code className="verify-code">{myFingerprint.replace(/(.{4})/g, "$1 ").trim()}</code>
                </div>
              )}
            </div>
            <p className="verify-hint">{t("On their screen the two are swapped: their “You” must equal your “{name}”.", { name: target.name })}</p>
          </details>
        )}
        <fieldset className="info-actions" aria-label={t("Conversation actions")}>
          {fp && (
            <button className="info-action" onClick={() => navigator.clipboard?.writeText(fp)
              .then(() => toast(t("Fingerprint copied"), "success"))
              .catch(() => toast(t("Could not copy"), "error"))}>
              <Icon name="copy" size={16} /> {t("Copy fingerprint")}
            </button>
          )}
          {onRename && !target.placeholder && (
            <button className="info-action" onClick={() => { onClose(); onRename(target); }}>
              <Icon name="edit" size={16} /> {t("Rename")}
            </button>
          )}
          {onSaveContact && !target.placeholder && accepted && !target.isContact && (
            <button className="info-action" onClick={() => { onClose(); onSaveContact(target); }}>
              <Icon name="user" size={16} /> {t("Save to contacts")}
            </button>
          )}
          {onDisconnect && !target.placeholder && online && (
            <button className="info-action" onClick={() => { onClose(); onDisconnect(target); }}>
              <Icon name="x" size={16} /> {t("Disconnect")}
            </button>
          )}
          {onBlock && !target.placeholder && accepted && !target.blocked && (
            <button className="info-action is-danger" onClick={() => { onClose(); onBlock(target); }}>
              <Icon name="ban" size={16} /> {t("Block")}
            </button>
          )}
          {onDelete && (
            <button className="info-action is-danger" onClick={() => { onClose(); onDelete(target); }}>
              <Icon name="trash" size={16} /> {target.placeholder ? t("Stop listening") : t("Delete conversation")}
            </button>
          )}
        </fieldset>
      </div>
    </Modal>
  );
}
