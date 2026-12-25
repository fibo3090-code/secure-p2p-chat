// Unified Messages surface — conversation list + chat pane. Clean port of the
// mockup's chat.jsx, driven by live data adapted in lib/bridge.js.
import { memo, useCallback, useMemo, useRef, useEffect, useState, useSyncExternalStore } from "react";
import { Icon } from "../lib/Icon.jsx";
import { api, fmtDay, friendlyError } from "../lib/bridge.js";
import { shrinkPreview, trimPreviews } from "../lib/thumbnail.js";
import { toast } from "../lib/toast.js";
import { getDraft, setDraft, restoreDraft, subscribeDrafts } from "../lib/drafts.js";
import { cx, Avatar, IconButton, Button, Modal, arrowNav, usePopover } from "./ui.jsx";
import { fileKind, splitName } from "../lib/fileKind.js";
import { Logo } from "./Logo.jsx";
import { useT } from "../i18n/I18n.jsx";
import { t as tr, tn as trn, N_ } from "../i18n/index.js";

const IMAGE_RE = /\.(png|jpe?g|gif|webp|bmp)$/i;
const isImageName = (name) => IMAGE_RE.test(name || "");

// Render message text with http(s) URLs clickable. Opening goes through the
// bridge's open_url (scheme re-checked there) so links launch the system
// browser, never navigate the webview. Trailing punctuation stays text.
//
// A URL ends at the first Unicode format character (\p{Cf}: bidi overrides and
// isolates, zero-width characters). The text is the peer's, and an override
// inside a link made `https://evil.example/\u202Emoc.knab` display as a
// different address from the one it opened (UI-11).
const URL_RE = /(https?:\/\/[^\s<>"'\p{Cf}]+)/giu;
export function LinkifiedText({ text }) {
  const parts = String(text ?? "").split(URL_RE);
  if (parts.length === 1) return <>{text}</>;
  return (
    <>
      {parts.map((part, i) => {
        if (i % 2 === 0) return part;
        const trimmed = part.replace(/[.,;:!?)\]]+$/, "");
        const rest = part.slice(trimmed.length);
        return (
          <span key={i}>
            <a className="msg-link" href={trimmed} title={trimmed} draggable={false}
              onAuxClick={(e) => e.preventDefault()}
              onClick={(e) => { e.preventDefault(); api.openUrl(trimmed).catch(() => {}); }}>
              {trimmed}
            </a>
            {rest}
          </span>
        );
      })}
    </>
  );
}

function ChatMenu({ contact, onVerify, onRename, onDelete, onInfo, onDisconnect, onSaveContact, onBlock }) {
  const { t } = useT();
  const { open, setOpen, close, ref } = usePopover();
  const item = (fn) => () => { close(); fn && fn(contact); };
  // A listener has no peer yet, so there is nothing to verify and nothing to
  // rename it after: offering either was a control that could only fail.
  const isPlaceholder = contact.placeholder;
  return (
    <div className="chat-head-actions">
      <IconButton name="info" label={t("Conversation info")} onClick={() => onInfo && onInfo(contact)} />
      <div className="pop-wrap" ref={ref}>
        <IconButton name="more" label={t("More actions")} active={open} aria-haspopup="menu" aria-expanded={open}
          onClick={() => setOpen((o) => !o)} />
        {open && (
          <div className="pop-menu" role="menu" onKeyDown={arrowNav('[role="menuitem"]')}
            ref={(el) => { if (el && !el.contains(document.activeElement)) el.querySelector('[role="menuitem"]')?.focus(); }}>
            {!isPlaceholder && (
              <button role="menuitem" onClick={item(onVerify)}><Icon name="fingerprint" size={15} />{" "}
                {/* The code is shown while connecting; afterwards there is
                    only the pair of fingerprints to look at. */}
                {contact.trust === "verified" ? t("Show fingerprints") : t("Verify safety code")}</button>
            )}
            {!isPlaceholder && (
              <button role="menuitem" onClick={item(onRename)}><Icon name="edit" size={15} /> {t("Rename")}</button>
            )}
            {!isPlaceholder && contact.trust === "verified" && !contact.isContact && onSaveContact && (
              <button role="menuitem" onClick={item(onSaveContact)}><Icon name="user" size={15} /> {t("Save to contacts")}</button>
            )}
            {!isPlaceholder && contact.state === "connected" && onDisconnect && (
              <button role="menuitem" onClick={item(onDisconnect)}><Icon name="x" size={15} /> {t("Disconnect")}</button>
            )}
            <hr className="pop-sep" />
            {!isPlaceholder && contact.trust === "verified" && !contact.blocked && onBlock && (
              <button role="menuitem" className="is-danger" onClick={item(onBlock)}><Icon name="ban" size={15} /> {t("Block")}</button>
            )}
            <button role="menuitem" className="is-danger" onClick={item(onDelete)}>
              <Icon name="trash" size={15} /> {isPlaceholder ? t("Stop listening") : t("Delete conversation")}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

const STATE_LABEL = { connected: N_("Connected"), hosting: N_("Listening for a peer"), offline: N_("Offline"), connecting: N_("Connecting…") };
const TRANSPORT_WORD = { direct: N_("Direct"), relay: N_("Via relay"), server: N_("Via server") };

// What a listener shows instead of an empty, black thread: the address a peer
// needs, ready to copy. "Share your address" with no address on screen was a
// dead end.
function HostingCard({ onStop, paused }) {
  const { t } = useT();
  const [addr, setAddr] = useState(null);
  const [invite, setInvite] = useState("");
  useEffect(() => {
    let live = true;
    api.myAddresses().then((a) => live && setAddr(a)).catch(() => {});
    api.myInviteLink().then((l) => live && setInvite(l || "")).catch(() => {});
    return () => { live = false; };
  }, []);
  // `done` is the whole, translated confirmation ("Address copied").
  const copy = (text, done) => navigator.clipboard?.writeText(text)
    .then(() => toast(done, "success"))
    .catch(() => toast(t("Could not copy"), "error"));
  const lines = [
    addr?.local && { label: t("On this network"), copyLabel: t("Copy on this network address"), value: addr.local },
    addr?.external && { label: t("Over the internet"), copyLabel: t("Copy over the internet address"), value: addr.external },
  ].filter(Boolean);
  return (
    <div className={cx("hosting-card", paused && "is-paused")}>
      <span className="hosting-pulse" aria-hidden="true"><Icon name={paused ? "ban" : "radio"} size={24} /></span>
      <div className="hosting-h">{paused ? t("Paused — not accepting new peers") : t("Waiting for someone to connect")}</div>
      <p className="hosting-p">
        {paused
          ? t("New peers are refused while “Accept new peers” is off. Turn it back on from the status under the Chats title.")
          : t("Give the other person one of these. When they connect you'll both see a safety code to compare before anything is sent.")}
      </p>
      {lines.length > 0 ? (
        <div className="hosting-addrs">
          {lines.map((l) => (
            <div key={l.label} className="hosting-addr">
              <span className="hosting-addr-l">{l.label}</span>
              <code className="hosting-addr-v">{l.value}</code>
              <button className="hosting-copy" onClick={() => copy(l.value, t("Address copied"))} aria-label={l.copyLabel}>
                <Icon name="copy" size={14} /> {t("Copy")}
              </button>
            </div>
          ))}
        </div>
      ) : (
        <div className="hosting-p">{t("Looking up your address…")}</div>
      )}
      <div className="hosting-actions">
        {invite && (
          <Button size="sm" variant="ghost" icon="link" onClick={() => copy(invite, t("Invite link copied"))}>{t("Copy invite link")}</Button>
        )}
        {onStop && <Button size="sm" variant="danger-ghost" icon="x" onClick={onStop}>{t("Stop listening")}</Button>}
      </div>
    </div>
  );
}

// Shown in place of the composer when there is nobody to write to yet. A
// conversation with a verified peer keeps its composer offline (messages wait
// and go out on reconnect); one that never had a peer cannot, so say which
// situation this is and what would fix it.
const OFFLINE_NOTICE = {
  offline: N_("Not connected — messages can't be sent yet. Reconnect to this peer, or ask them to connect to you."),
  hosting: N_("Waiting for a peer to connect. Share your address, then you can start the conversation."),
  connecting: N_("Connecting… you'll be able to send as soon as the peer answers."),
};

// The markers beside a conversation are icons and a bare count, so a screen
// reader reached the row and announced only the name and preview — the
// unverified warning and the unread badge, the two things that decide whether
// you open it, were invisible. Spelled out here and stitched into the row's
// text, hidden from sight.
export function rowStatusLabel(c) {
  const bits = [];
  if (c.unread > 0) bits.push(trn(c.unread, "{n} unread message", "{n} unread messages"));
  if (c.kind === "group") bits.push(tr("group"));
  if (c.kind === "channel") bits.push(tr("channel"));
  if (c.transport === "relay") bits.push(tr("over a relay"));
  if (c.transport === "server") bits.push(tr("over a community server"));
  if (c.state === "hosting") bits.push(tr("hosting, waiting for a peer"));
  else if (c.state === "connected") bits.push(tr("connected"));
  else if (c.state === "connecting") bits.push(tr("connecting"));
  else bits.push(tr("offline"));
  if (c.nameFromPeer) bits.push(tr("name chosen by them"));
  if (c.trust === "verified" && c.state !== "hosting") bits.push(c.codeUnchecked ? tr("safety code not compared") : tr("verified"));
  if (c.trust === "unverified" && c.state !== "hosting") bits.push(tr("not verified"));
  return bits.join(", ");
}

// Memoised by value, not by identity: the conversation list is rebuilt from a
// fresh bridge payload on every poll tick, so every row object is new each time
// and the default shallow compare would never hit. Comparing the fields the row
// actually renders is what stops an idle poll from re-rendering the whole list.
// `onSelect` is compared by identity, so its owner must keep it stable.
function convRowsEqual(a, b) {
  if (a.onSelect !== b.onSelect || a.active !== b.active || a.paused !== b.paused || a.tabStop !== b.tabStop) return false;
  const x = a.c;
  const y = b.c;
  return (
    x.id === y.id && x.name === y.name && x.last === y.last && x.lastT === y.lastT &&
    x.typing === y.typing && x.kind === y.kind && x.transport === y.transport &&
    x.state === y.state && x.trust === y.trust && x.unread === y.unread &&
    x.lastFromMe === y.lastFromMe && x.nameFromPeer === y.nameFromPeer &&
    x.codeUnchecked === y.codeUnchecked
  );
}

const ConvRow = memo(function ConvRow({ c, active, onSelect, paused, tabStop = true }) {
  // Subscribes the row to language changes, which its by-value memo would
  // otherwise hide.
  const { t } = useT();
  const status = rowStatusLabel(c);
  const hosting = c.state === "hosting";
  return (
    <button
      className={cx("conv-row", active && "is-active", c.unread > 0 && "has-unread")}
      role="option"
      aria-selected={active}
      tabIndex={tabStop ? 0 : -1}
      onClick={() => onSelect(c.id)}
    >
      <Avatar name={c.name} size={44} state={hosting ? undefined : c.state}
        party={c.trust === "party"} icon={hosting ? "radio" : undefined} />
      <div className="conv-main">
        <div className="conv-line1">
          <span className={cx("conv-name", c.nameFromPeer && "is-claimed")}
            title={c.nameFromPeer ? tr("They chose this name themselves. Only the safety code shows who they are.") : undefined}>{c.name}</span>
          {/* Part of the row's text rather than an aria-label over it: a label
              replaced the time and the preview, so a reader never heard them
              and voice control could not match what is on screen. */}
          <span className="sr-only">. {status}. </span>
          <span className="conv-time">{c.lastT}</span>
        </div>
        <div className="conv-line2">
          <span className="conv-preview">
            {/* aria-hidden on the markers beside it: each is said in words in
                the hidden status above. */}
            {c.typing ? <em className="conv-typing">{t("typing…")}</em>
              : <>{c.lastFromMe && c.last && <span className="conv-you">{t("You: ")}</span>}{c.last}</>}
          </span>
          <span className="conv-markers" aria-hidden="true">
            {c.kind === "group" && <Icon name="users" size={12} />}
            {c.kind === "channel" && <Icon name="hash" size={12} />}
            {hosting && (paused
              ? <span className="conv-chip is-paused">{t("Paused")}</span>
              : <span className="conv-chip is-hosting">{t("Listening")}</span>)}
            {c.transport === "relay" && <span className="conv-chip" title={t("Via relay")}>{t("Relay")}</span>}
            {c.transport === "server" && <span className="conv-chip" title={t("Via server")}>{t("Server")}</span>}
            {/* Only a real peer can be unverified. A listener with nobody on
                the other end used to wear the same warning, and a warning that
                shows up where nothing is wrong is one people learn to skip. */}
            {c.unread > 0 && <span className="conv-unread">{c.unread > 99 ? "99+" : c.unread}</span>}
          </span>
        </div>
      </div>
    </button>
  );
}, convRowsEqual);

export function ConvList({ contacts, activeId, onSelect, onAdd, query, setQuery, connectedCount = 0, gateClosed = false, status }) {
  const { t, tn } = useT();
  const filtered = useMemo(
    () => contacts.filter((c) => c.name.toLowerCase().includes(query.toLowerCase())),
    [contacts, query],
  );
  // Total unread, announced politely. A badge appearing on a row the user is
  // not looking at is otherwise a purely visual event.
  const totalUnread = useMemo(
    () => filtered.reduce((n, c) => n + (c.unread || 0), 0),
    [filtered],
  );
  return (
    <div className="conv-list">
      <div className="conv-head">
        <div className="conv-head-txt">
          <h1 className="conv-title">{t("Chats")}</h1>
          {status || (
            <span className="conv-sub">
              {connectedCount > 0
                ? <><span className="conv-sub-dot" aria-hidden="true" />{tn(connectedCount, "{n} connected", "{n} connected")}</>
                : t("Nobody connected")}
            </span>
          )}
        </div>
        <button className="conv-add" onClick={onAdd} title={t("New connection")} aria-label={t("New connection")}>
          <Icon name="compose" size={17} />
        </button>
      </div>
      <label className="conv-search">
        <Icon name="search" size={15} />
        <input placeholder={t("Search")} aria-label={t("Search conversations")}
          value={query} onChange={(e) => setQuery(e.target.value)} />
      </label>
      <div className="sr-only" role="status" aria-live="polite">
        {totalUnread > 0 ? tn(totalUnread, "{n} unread message", "{n} unread messages") : t("No unread messages")}
      </div>
      {/* listbox/option: the rows are a single-select list of conversations,
          not a run of unrelated buttons, so a reader announces "3 of 12"
          instead of leaving the user to count. */}
      <div className="conv-scroll" role="listbox" aria-label={t("Conversations")} onKeyDown={arrowNav('[role="option"]')}>
        {filtered.map((c, i) => (
          <ConvRow key={c.id} c={c} active={activeId === c.id} onSelect={onSelect} paused={gateClosed}
            tabStop={activeId ? activeId === c.id : i === 0} />
        ))}
        {filtered.length === 0 && (
          <div className="conv-empty">
            {contacts.length === 0 ? (
              <>
                {t("No conversations yet.")}
                <button className="conv-empty-cta" onClick={onAdd}>
                  <Icon name="plus" size={14} /> {t("Start a connection")}
                </button>
              </>
            ) : (
              t("No conversations match your search.")
            )}
          </div>
        )}
      </div>
    </div>
  );
}

// A sent message's delivery state, as an icon with its word attached. A clock:
// written while the peer was offline, still on this device. One tick: sent
// from this device. Two: the peer's app confirmed receipt. An alert: a file
// whose sending was cut short, which they cannot have.
function Receipt({ delivered, queued, failed }) {
  const { t } = useT();
  if (queued === "waiting") {
    return <span className="msg-receipt is-queued" title={t("Waiting — sent when they're back online")}><Icon name="clock" size={13} /><span className="sr-only">{t("Waiting to send")}</span></span>;
  }
  if (queued === "held" || failed) {
    return <span className="msg-receipt is-held" title={t("Not sent")}><Icon name="alert" size={13} /><span className="sr-only">{t("Not sent")}</span></span>;
  }
  return delivered
    ? <span className="msg-receipt is-delivered" title={t("Delivered")}><Icon name="checkCheck" size={14} /><span className="sr-only">{t("Delivered")}</span></span>
    : <span className="msg-receipt" title={t("Sent")}><Icon name="check" size={14} /><span className="sr-only">{t("Sent")}</span></span>;
}

// Under a message that has not left this device: what will happen to it, and
// the way to take it back. A held one (the peer's key changed after it was
// written) is never sent on its own, so it also carries the explicit Send.
function QueuedActions({ m, peerName, online, onSendQueued, onDiscardQueued }) {
  const { t } = useT();
  const held = m.queued === "held";
  return (
    <div className={cx("msg-queued", held && "is-held")}>
      <span className="msg-queued-txt">
        {held
          ? (peerName
            ? t("Not sent — {name}'s safety key changed after you wrote this.", { name: peerName })
            : t("Not sent — their safety key changed after you wrote this."))
          : (peerName
            ? t("Waiting — sent when {name} is back online", { name: peerName })
            : t("Waiting — sent when they're back online"))}
      </span>
      {held && (
        <button className="msg-queued-btn" disabled={!online}
          title={online ? t("Send it now, to the key this conversation trusts now") : t("Not connected")}
          onClick={() => onSendQueued && onSendQueued(m)}>{t("Send")}</button>
      )}
      <button className="msg-queued-btn" onClick={() => onDiscardQueued && onDiscardQueued(m)}
        aria-label={t("Delete this unsent message")}>{t("Delete")}</button>
    </div>
  );
}

function MessageItemInner({ m, preview, onOpen, onReveal, pos = "single", peerName, online, onSendQueued, onDiscardQueued }) {
  const { t } = useT();
  if (m.kind === "system") {
    return (
      <div className={cx("sys-msg", m.warn && "is-warn", m.ok && "is-ok")}>
        <Icon name={m.warn ? "alert" : m.ok ? "shieldCheck" : "lock"} size={13} />
        <span>{m.text}</span>
        <span className="sys-t">{m.t}</span>
      </div>
    );
  }
  const mine = m.from === "me";
  if (m.kind === "file") {
    const done = m.progress >= 100;
    const kind = fileKind(m.name);
    // A received file the OS would execute says so on the card, before anyone
    // clicks it. The refusal itself stays in the bridge — this is the warning
    // label on the box, not the lock on it.
    const risky = kind.risky && !mine;
    const { stem, ext } = splitName(m.name);
    // Name the folder the file actually went to. Hardcoding "Downloads" was
    // wrong for anyone who picked a different download folder — and this card
    // is the only place the app ever says where a received file landed.
    const where = done
      // Mine follows the receipt beside it: "Sent" next to a double tick read
      // as a contradiction once the file was delivered.
      // Until their receipt, the file sits with them unsaved (they may still
      // have to accept it): "Sent" alone read as received.
      // With the connection gone before any receipt, nobody can say.
      ? (mine ? (m.delivered ? t("Delivered") : m.failed ? t("Not sent") : m.awaiting ? t("Sent — not saved yet") : t("Sent — no confirmation")) : m.dir ? t("Saved to {folder}", { folder: m.dir }) : t("Saved"))
      : `${m.progress}%`;
    const canOpen = done && m.hasPath;
    const open = canOpen && onOpen ? () => onOpen(m) : undefined;
    return (
      <div className={cx("msg-row", mine ? "is-mine" : "is-them", "pos-" + pos)}>
        <div className={cx("file-card", mine && "is-mine", canOpen && "is-openable", risky && "is-risky")}>
          {preview && (
            <button className="file-thumb" onClick={open} title={t("Open {name}", { name: m.name })}>
              <img src={preview} alt={m.name} loading="lazy" />
            </button>
          )}
          <span className="sr-only">{mine ? t("You sent a file: ") : peerName ? t("{name} sent a file: ", { name: peerName }) : t("They sent a file: ")}</span>
          <div className="file-card-row">
            <button className="file-ic" onClick={open} disabled={!canOpen}
              aria-label={canOpen ? t("Open {name}", { name: m.name }) : m.name}
              title={canOpen ? t("Open file") : undefined}><Icon name={kind.icon} size={20} /></button>
            <button className="file-meta" onClick={open} disabled={!canOpen}
              title={m.path || (canOpen ? t("Open file") : undefined)}>
              <div className="file-name">
                {/* The final extension is the one the OS acts on, so it is the
                    one that must not be lost to an ellipsis: a long stem
                    truncates, ".exe" never does. */}
                <span className="file-stem">{ext ? stem : m.name}</span>
                {ext && <span className={cx("file-ext", risky && "is-risky")}>.{ext}</span>}
              </div>
              <div className="file-sub">
                {risky
                  ? <span className="file-risk"><Icon name="alert" size={12} /> {t("Program — runs code if opened")}</span>
                  : <span>{kind.label} · {m.size}</span>}
              </div>
            </button>
            {canOpen && (
              <button className="file-reveal" title={t("Show in folder")} aria-label={t("Show {name} in folder", { name: m.name })}
                onClick={() => onReveal && onReveal(m)}><Icon name="folder" size={16} /></button>
            )}
          </div>
          <div className="file-foot">
            <span className="file-where" title={m.path || undefined}>
              {risky ? <>{m.size} · {where}</> : where}
            </span>
            <span className="msg-meta">
              {m.t}
              {mine && done && <Receipt delivered={m.delivered} failed={m.failed} />}
            </span>
          </div>
        </div>
      </div>
    );
  }
  const queued = mine && m.queued;
  return (
    <div className={cx("msg-row", mine ? "is-mine" : "is-them", "pos-" + pos, queued && "is-queued")}>
      <div className="msg-bubble">
        {m.author && !mine && <span className="msg-author">{m.author}</span>}
        {/* Left/right is a visual cue only; say who wrote it. */}
        <span className="sr-only">{mine ? t("You: ") : (m.author || peerName) ? t("{name}: ", { name: m.author || peerName }) : t("Them: ")}</span>
        <span className="msg-text"><LinkifiedText text={m.text} /></span>
        {/* The spacer reserves room for the timestamp on the last line, so
            short messages keep it inline and long ones never run under it. */}
        <span className="msg-meta-spacer" aria-hidden="true" />
        <span className="msg-meta">
          <time dateTime={m.ts || undefined}>{m.t}</time>
          {mine && <Receipt delivered={m.delivered} queued={m.queued} />}
        </span>
      </div>
      {queued && <QueuedActions m={m} peerName={peerName} online={online}
        onSendQueued={onSendQueued} onDiscardQueued={onDiscardQueued} />}
    </div>
  );
}

// Memoised by value. `chatToContact` rebuilds the whole message array from a
// fresh bridge payload on every poll tick, so each `m` is a new object and the
// default shallow compare never hits — a 150-message thread re-rendered every
// row, several times a second, for the entire time the app was open. Comparing
// the fields a row actually renders makes an idle tick cost nothing.
function messagesEqual(a, b) {
  if (a.preview !== b.preview || a.onOpen !== b.onOpen || a.onReveal !== b.onReveal || a.pos !== b.pos ||
      a.peerName !== b.peerName || a.online !== b.online || a.onSendQueued !== b.onSendQueued ||
      a.onDiscardQueued !== b.onDiscardQueued) return false;
  const x = a.m;
  const y = b.m;
  return (
    x.id === y.id && x.kind === y.kind && x.text === y.text && x.t === y.t &&
    x.from === y.from && x.author === y.author && x.delivered === y.delivered && x.failed === y.failed && x.awaiting === y.awaiting && x.queued === y.queued &&
    x.name === y.name && x.size === y.size && x.progress === y.progress &&
    x.hasPath === y.hasPath && x.path === y.path && x.dir === y.dir &&
    x.warn === y.warn && x.ok === y.ok && x.ts === y.ts
  );
}

const MessageItem = memo(MessageItemInner, messagesEqual);

function transferPct(t) {
  return t.size > 0 ? Math.min(100, Math.round((t.received / t.size) * 100)) : 0;
}

function transferLabel(t) {
  if (t.status === "failed") return t.error || tr("failed");
  if (t.status === "cancelled") return tr("cancelled");
  if (t.status === "done") return tr("done");
  if (t.status === "awaiting") return tr("incoming file");
  return `${transferPct(t)}%`;
}

// Live progress cards for the conversation's in-flight file transfers, so a
// large send/receive shows movement instead of nothing until completion.
// An "awaiting" transfer is an incoming offer: it shows Accept / Decline
// instead of a progress bar (nothing is saved until the user accepts).
// In-flight transfers get a cancel button (either direction).
function TransferBar({ transfers, onAccept, onDecline, onCancel }) {
  const { t: tx } = useT();
  if (!transfers || transfers.length === 0) return null;
  return (
    <div className="transfer-bar">
      {transfers.map((t) => (
        <div key={t.id} className={cx("transfer-item", "is-" + t.status)}>
          <Icon name={t.direction === "outgoing" ? "arrowUp" : "arrowDown"} size={13} />
          <span className="transfer-name">{t.filename}</span>
          {t.status === "awaiting" && t.direction !== "outgoing" ? (
            <span className="transfer-offer">
              <Button icon="check" onClick={() => onAccept && onAccept(t)}>{tx("Accept")}</Button>
              <Button variant="danger-ghost" icon="x" onClick={() => onDecline && onDecline(t)}>{tx("Decline")}</Button>
            </span>
          ) : (
            <div className="transfer-track"><div className="transfer-fill" style={{ width: `${transferPct(t)}%` }} /></div>
          )}
          <span className="transfer-pct mono">{transferLabel(t)}</span>
          {t.cancellable && (
            <button
              className="transfer-cancel"
              title={tx("Cancel transfer")}
              aria-label={tx("Cancel transfer of {name}", { name: t.filename })}
              onClick={() => onCancel && onCancel(t.id)}
            >
              <Icon name="x" size={12} />
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

// The three real ways to reach someone for the first time. There is no account
// system and no directory, so a user arriving from a mainstream messenger has
// no working mental model — spelling the options out here is the difference
// between "this app is broken" and a first successful connection.
const START_PATHS = [
  {
    mode: "invite",
    icon: "user",
    title: N_("Send them an invite link"),
    body: N_("Copy your link and send it however you already talk — chat, email, a message. They paste it in and connect."),
    hint: N_("Easiest if you can reach them somewhere else already"),
  },
  {
    mode: "connect",
    icon: "send",
    title: N_("Dial their address"),
    body: N_("If they are already hosting, enter the address they gave you (like 192.168.1.40:12345) and connect."),
    hint: N_("Works on the same network with no setup"),
  },
  {
    mode: "host",
    icon: "server",
    title: N_("Let them come to you"),
    body: N_("Start listening and share the address the app shows you. They dial it from their side."),
    hint: N_("Across the internet this needs a port forward or a relay"),
  },
];

function GetStarted({ onStart }) {
  const { t } = useT();
  return (
    <div className="chat-pane chat-start">
      <div className="chat-start-inner">
        <div className="chat-start-head">
          <span className="chat-empty-ic"><Icon name="shieldCheck" size={26} /></span>
          <div>
            <div className="chat-start-h">{t("Let’s get you connected")}</div>
            <div className="chat-start-p">
              {t("There are no accounts here and no directory to search — your messages go straight to the other person. That means the first connection takes one deliberate step. Pick whichever is easiest:")}
            </div>
          </div>
        </div>

        <div className="chat-start-paths">
          {START_PATHS.map((p) => (
            <button key={p.mode} className="start-card" onClick={() => onStart(p.mode)}>
              <span className="start-card-ic"><Icon name={p.icon} size={18} /></span>
              <span className="start-card-txt">
                <span className="start-card-h">{t(p.title)}</span>
                <span className="start-card-b">{t(p.body)}</span>
                <span className="start-card-hint">{t(p.hint)}</span>
              </span>
              <span className="start-card-go"><Icon name="chevronRight" size={16} /></span>
            </button>
          ))}
        </div>

        <div className="chat-start-foot">
          <Icon name="fingerprint" size={14} />
          <span>
            {t("When you connect, both of you will see the same six digits and three emoji. Read them out over a call — if they match, nobody is in the middle. That check is what makes the encryption mean something.")}
          </span>
        </div>
      </div>
    </div>
  );
}

// How many messages render at once. Long histories only mount their tail, so a
// 10k-message thread doesn't re-render thousands of nodes on every poll tick;
// "Show earlier messages" widens the window on demand.
const MSG_WINDOW = 150;

// Messages closer together than this, from the same side, are one "turn".
const GROUP_GAP_MS = 5 * 60 * 1000;

// How much image preview data one conversation holds, in characters of `data:`
// URL. Photos are reduced to the size they are drawn at (`shrinkPreview`), so
// this is hundreds of pictures; it exists for what cannot be reduced, such as
// a thread full of 4 MiB animations.
const PREVIEW_BUDGET = 48 * 1024 * 1024;

// Images fetched at once. One slow file no longer holds up the others, and the
// bridge never reads a whole thread's worth together.
const PREVIEW_FETCHES = 2;

/// Whether this conversation has a message box: connected, or away with a
/// verified peer to keep messages for.
export function canWriteTo(contact) {
  if (!contact || contact.state === "hosting") return false;
  if (contact.state === "connected") return true;
  return !contact.blocked && contact.state !== "connecting" && contact.trust === "verified";
}

/// A date break is a structural divider, not decoration: without the role a
/// screen reader reads the date as a stray line of text between two messages,
/// with nothing saying the thread has moved to another day.
export function DaySeparator({ day }) {
  const { t } = useT();
  return (
    <div className="day-sep" role="separator" aria-label={t("Messages from {day}", { day })}>
      <span>{day}</span>
    </div>
  );
}

/// The message box. It owns the draft (one per conversation, see `drafts.js`),
/// so a keystroke renders this and not the whole thread. `onSend(id, text)`
/// resolves to `false` when the text did not go, and it comes back.
function Composer({ contact, online, clipTitle, clipDisabled, onSend, onSendFile }) {
  const { t } = useT();
  const id = contact.id;
  const draft = useSyncExternalStore(subscribeDrafts, () => getDraft(id));
  const send = async () => {
    const text = draft.trim();
    if (!text) return;
    setDraft(id, "");
    if (await onSend(id, text) === false) restoreDraft(id, text);
  };
  const first = contact.name.split(" ")[0];
  return (
    <div className={cx("composer", !online && "is-offline")}>
      <div className={cx("composer-box", !online && "is-off")}>
        {/* Files still need a live session: a transfer streams, it is not
            something to keep on disk for later. */}
        <button className="composer-clip" title={clipTitle} aria-label={clipTitle} disabled={clipDisabled}
          onClick={() => onSendFile && onSendFile(contact)}><Icon name="paperclip" size={19} /></button>
        <textarea className="composer-input" id="composer-input" rows={1}
          aria-label={online ? t("Message {name}", { name: contact.name }) : t("Message {name} — sent when they're back online", { name: contact.name })}
          placeholder={online
            ? t("Message {name}", { name: first })
            : t("Message {name} — sent when they're back online", { name: first })}
          value={draft} onChange={(e) => setDraft(id, e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void send(); } }} />
        <button className={cx("composer-send", draft.trim() && "is-ready")}
          onClick={send} title={online ? t("Send (Enter)") : t("Send when they're back online (Enter)")}
          aria-label={online ? t("Send") : t("Send when they're back online")}>
          <Icon name={online ? "send" : "clock"} size={17} />
        </button>
      </div>
    </div>
  );
}

export function ChatPane({ contact, onVerify, onRename, onDelete, onInfo, onDisconnect, onSaveContact, onBlock, onUnblock, onSendFile, onSend, onSendQueued, onDiscardQueued, transfers, onAcceptTransfer, onDeclineTransfer, onCancelTransfer, isFirstRun, onStart, onLoadEarlier, reconnectContact, onReconnect, gateClosed, waiting, onJump }) {
  const { t, tn, tj } = useT();
  const scrollRef = useRef(null);
  const [shown, setShown] = useState(MSG_WINDOW);
  // Inline previews for image files, fetched once per message id (null =
  // asked, not previewable) so the poll-driven re-renders never refetch.
  const [previews, setPreviews] = useState({});
  // A peer-sent file the OS would execute, held for the user's confirmation.
  const [riskyOpen, setRiskyOpen] = useState(null);
  const requested = useRef(new Set());
  const contactId = contact ? contact.id : null;
  // The bridge sends only the newest part of a long conversation; `total` is
  // how many messages it really has. Counting `messages.length` would stop
  // moving once the part is full, and new arrivals with it.
  const messageCount = contact ? (contact.total ?? contact.messages.length) : 0;
  // The conversation on screen *now*, for async work started on an earlier
  // render to check before it writes (see the preview effect below).
  const visibleContact = useRef(contactId);
  const messageOrder = useRef([]);
  messageOrder.current = contact ? contact.messages : [];
  useEffect(() => {
    visibleContact.current = contactId;
    setShown(MSG_WINDOW);
    setPreviews({});
    requested.current = new Set();
  }, [contactId]);
  // Follow the thread only when the reader is already at the bottom. Yanking
  // someone reading history down to every new arrival loses their place; a
  // pill says something arrived instead.
  const atBottom = useRef(true);
  const [newBelow, setNewBelow] = useState(false);
  const toBottom = () => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
    setNewBelow(false);
  };
  useEffect(() => { atBottom.current = true; toBottom(); }, [contactId]);
  useEffect(() => {
    if (atBottom.current) toBottom(); else setNewBelow(true);
  }, [messageCount]);
  const showEarlier = () => {
    const next = shown + MSG_WINDOW;
    setShown(next);
    if (next > contact.messages.length && contact.messages.length < messageCount && onLoadEarlier) onLoadEarlier(next);
  };
  const onThreadScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    if (atBottom.current) setNewBelow(false);
  };
  // Which file cards are currently previewable. Keying the effect on this —
  // rather than on the message count — means a card that becomes eligible
  // without the thread growing (it gains a path, or finishes) still gets its
  // thumbnail. `requested` keeps repeat evaluations idempotent.
  const previewKey = (contact ? contact.messages.slice(-shown) : [])
    .filter((m) => m.kind === "file")
    .map((m) => `${m.id}:${m.hasPath ? 1 : 0}:${m.progress}`)
    .join(",");
  useEffect(() => {
    if (!contact) return;
    const want = contact.messages
      .slice(-shown)
      .filter((m) => m.kind === "file" && m.hasPath && m.progress >= 100 &&
                     isImageName(m.name) && !requested.current.has(m.id));
    if (want.length === 0) return;
    want.forEach((m) => requested.current.add(m.id));
    const forContact = contact.id;
    // Newest first — that is what is on screen — and each shown as soon as it
    // is ready: waiting for the whole batch left a thread of photos blank until
    // the last one had crossed the bridge.
    const queue = want.reverse();
    const worker = async () => {
      for (let m = queue.shift(); m; m = queue.shift()) {
        if (visibleContact.current !== forContact) return;
        let url = null;
        try { url = await shrinkPreview(await api.filePreview(forContact, m.id)); } catch { /* plain card */ }
        show(m.id, url);
      }
    };
    const show = (id, url) => {
      // Dropped only if the user has since switched conversations. This used
      // to be an effect-cleanup flag, so *any* re-run cancelled the write —
      // and the effect re-runs whenever another file card's progress ticks.
      // The ids were already in `requested`, so a thumbnail fetched during
      // someone else's transfer was thrown away and never asked for again.
      //
      // Bounded: `requested` still remembers what was asked for, so an evicted
      // preview is not re-fetched in a loop — it simply renders as a plain card
      // until the conversation is reopened.
      if (visibleContact.current === forContact) {
        setPreviews((p) => trimPreviews({ ...p, [id]: url }, messageOrder.current.map((m) => m.id), PREVIEW_BUDGET));
      }
    };
    for (let i = 0; i < PREVIEW_FETCHES; i++) void worker();
  }, [contactId, previewKey, shown]); // eslint-disable-line react-hooks/exhaustive-deps -- `contact` changes identity every poll; previewKey captures what matters

  // Opening a peer's file can mean running their code. The bridge refuses
  // those unless confirmed and tells us what it is, so the click turns into a
  // question instead of an execution.
  // useCallback, because these are the props `MessageItem`'s memo compares by
  // identity — recreating them each render would defeat it entirely.
  const openFile = useCallback(async (m) => {
    try {
      const r = await api.openFile(contactId, m.id, false);
      // `opened === false`, not `blocked`: a file with no extension is held
      // back with an empty kind, which is falsy. An answer that does not say
      // whether it runs gets the stronger warning.
      if (r && r.opened === false) {
        setRiskyOpen({ msg: m, kind: r.blocked ?? "", runs: r.runs !== false, filename: r.filename || m.name });
      }
    } catch (e) { toast(friendlyError(e), "error"); }
  }, [contactId]);
  const confirmRiskyOpen = async () => {
    const target = riskyOpen;
    setRiskyOpen(null);
    if (!target) return;
    try { await api.openFile(contact.id, target.msg.id, false, true); }
    catch (e) { toast(friendlyError(e), "error"); }
  };
  // Revealing never launches anything, so it is never gated.
  const revealFile = useCallback((m) =>
    api.openFile(contactId, m.id, true)
      .catch((e) => toast(tr("Could not show the file: {error}", { error: friendlyError(e) }), "error")),
  [contactId]);

  const online = contact ? contact.state === "connected" : false;
  const hosting = contact ? contact.state === "hosting" : false;
  // A peer you have verified can be written to while they are away: the
  // bridge keeps the message in the conversation, marked waiting, and sends
  // it on reconnect. A conversation that never had a verified peer has
  // nobody to hold it for, so it keeps the notice alone — accepting text
  // there is how a typed paragraph used to disappear.
  // Blocked: nothing waits for them and nothing is offered to reach them —
  // the strip said "what you write is sent when you reconnect" to someone
  // whose every connection is refused.
  const blocked = !!contact && !!contact.blocked;
  const writable = canWriteTo(contact);
  const canQueue = writable && !online;
  // Verified means someone compared codes; a key the auto-trust setting
  // accepted is pinned but unchecked, and says so.
  const codeChecked = !!contact && contact.trust === "verified" && !contact.codeUnchecked;
  const canRedial = !!(reconnectContact && reconnectContact.reachable && reconnectContact.trust !== "blocked");
  const [redial, setRedial] = useState({ busy: false, failed: "" });
  useEffect(() => { setRedial({ busy: false, failed: "" }); }, [contactId]);
  const doReconnect = async () => {
    setRedial({ busy: true, failed: "" });
    try { await onReconnect(contact); setRedial({ busy: false, failed: "" }); }
    catch (e) { setRedial({ busy: false, failed: friendlyError(e) }); }
  };
  const copyInvite = () => api.myInviteLink()
    .then((l) => navigator.clipboard?.writeText(l))
    .then(() => toast(t("Invite link copied"), "success"))
    .catch(() => toast(t("Could not copy the invite link"), "error"));
  // One outgoing file at a time per conversation: `FileChunk` carries no
  // transfer id, so two concurrent sends interleave on the wire and corrupt
  // both files. The backend refuses the second send; the button must not
  // pretend otherwise.
  const sending = (transfers || []).some(
    (t) => t.direction === "outgoing" && (t.status === "pending" || t.status === "active"),
  );
  const clipTitle = !online
    ? t("Not connected")
    : sending
      ? t("Already sending a file in this conversation")
      : t("Send file");

  // The rendered window and its day separators, recomputed only when the thread
  // or the window actually changes. `Date` parsing per message on every poll
  // tick was the other half of the re-render cost.
  //
  // Declared before the early returns below: hooks must run in the same order on
  // every render, so this cannot move inside the JSX.
  const messages = contact ? contact.messages : null;
  const visible = useMemo(() => {
    if (!messages) return [];
    let lastDay = null;
    const rows = messages.slice(-shown).map((m, i) => {
      const day = m.ts ? new Date(m.ts).toDateString() : null;
      const sep = day && day !== lastDay ? fmtDay(m.ts) : null;
      if (day) lastDay = day;
      return { m, sep, key: m.id || `i${i}` };
    });
    // Group runs: consecutive messages from the same side, on the same day,
    // within a few minutes, read as one turn — tight spacing, and only the last
    // bubble of the run gets the "tail" corner. Every message keeps its own
    // timestamp; grouping changes the rhythm, never the information.
    const joins = (a, b) => a && b && !b.sep && a.m.kind !== "system" && b.m.kind !== "system" &&
      a.m.from === b.m.from && a.m.ts && b.m.ts &&
      Math.abs(new Date(b.m.ts) - new Date(a.m.ts)) < GROUP_GAP_MS;
    return rows.map((r, i) => {
      const prev = joins(rows[i - 1], r);
      const next = joins(r, rows[i + 1]);
      return { ...r, pos: prev && next ? "mid" : prev ? "last" : next ? "first" : "single" };
    });
  }, [messages, shown]);

  if (!contact) {
    // With nothing to select, "Select a conversation" is a dead end — and this
    // is exactly the moment a new user decides whether the app works. There are
    // no accounts and no directory here, so the first connection genuinely needs
    // explaining; show the three real paths instead of a shrug.
    if (isFirstRun) return <GetStarted onStart={onStart} />;
    return (
      <div className="chat-pane chat-empty">
        <div className="chat-empty-inner">
          <span className="chat-empty-logo"><Logo size={64} /></span>
          {waiting && waiting.total > 0 ? (
            <>
              <div className="chat-empty-h">
                {waiting.chats > 1
                  ? tn(waiting.total, "{n} unread message in {chats} conversations", "{n} unread messages in {chats} conversations", { chats: waiting.chats })
                  : tn(waiting.total, "{n} unread message", "{n} unread messages")}
              </div>
              <div className="chat-empty-p">
                {tj("{open} or pick a conversation on the left.", {
                  open: (
                    <button className="chat-empty-link" onClick={() => onJump && onJump(waiting.firstId)}>
                      {t("Open {name}", { name: waiting.firstName })}
                    </button>
                  ),
                })}
              </div>
            </>
          ) : (
            <>
              <div className="chat-empty-h">{t("Select a conversation")}</div>
              <div className="chat-empty-p">{t("Pick a conversation on the left, or start a new connection.")}</div>
            </>
          )}
        </div>
      </div>
    );
  }

  return (
    <div className="chat-pane">
      <header className="chat-head">
        <div className="chat-head-l">
          <Avatar name={contact.name} size={38} state={hosting ? undefined : contact.state}
            party={contact.trust === "party"} icon={hosting ? "radio" : undefined} />
          <div className="chat-head-info">
            <h2 className="chat-head-name">{contact.name}</h2>
            {/* Plain words, not a row of glyphs and a hex string: whether the
                peer is here, how the bytes travel, and whether you checked it
                is really them. The trust word is also the way to act on it. */}
            <div className="chat-head-sub">
              {blocked && !online
                ? <span className="chat-state state-txt-offline">{t("Blocked")}</span>
                : <span className={"chat-state state-txt-" + contact.state}>{STATE_LABEL[contact.state] ? t(STATE_LABEL[contact.state]) : null}</span>}
              {!hosting && (
                <>
                  {contact.nameFromPeer && (
                    <>
                      <span className="chat-dot" aria-hidden="true">·</span>
                      <span className="chat-claimed"
                        title={t("They chose this name themselves. Only the safety code shows who they are.")}>
                        {t("Name chosen by them")}
                      </span>
                    </>
                  )}
                  {contact.transport && contact.transport !== "direct" && (
                    <>
                      <span className="chat-dot" aria-hidden="true">·</span>
                      <span>{TRANSPORT_WORD[contact.transport] ? t(TRANSPORT_WORD[contact.transport]) : null}</span>
                    </>
                  )}
                  <span className="chat-dot" aria-hidden="true">·</span>
                  <button className={cx("chat-trust", codeChecked ? "is-ok" : "is-pending")}
                    onClick={() => onVerify && onVerify(contact)}
                    title={codeChecked ? t("Show fingerprints")
                      : contact.trust === "verified" ? t("Accepted automatically: compare safety codes to be sure it is them")
                      : t("How to verify this contact")}>
                    <Icon name={codeChecked ? "shieldCheck" : "shieldAlert"} size={13} />
                    {codeChecked ? t("Verified") : contact.trust === "verified" ? t("Not compared") : t("Not verified")}
                  </button>
                </>
              )}
            </div>
          </div>
        </div>
        <ChatMenu contact={contact} onVerify={onVerify} onRename={onRename} onDelete={onDelete} onInfo={onInfo}
          onDisconnect={onDisconnect} onSaveContact={onSaveContact} onBlock={onBlock} />
      </header>

      {/* A log: a screen reader announces arrivals in the open conversation,
          and the region is focusable so the keyboard can scroll history. */}
      <div className="chat-scroll" ref={scrollRef} role="log" aria-live="polite"
        aria-label={t("Messages with {name}", { name: contact.name })} tabIndex={0} onScroll={onThreadScroll}>
        {hosting && <HostingCard paused={gateClosed} onStop={onDelete ? () => onDelete(contact) : null} />}
        <div className="chat-thread" hidden={hosting && contact.messages.length === 0}>
          {!hosting && (
            // Said once, quietly, where the conversation starts: what protects
            // it and whether it has been checked. Nothing else in the thread
            // ever told the user their messages were encrypted.
            <button className={cx("e2e-note", codeChecked ? "is-ok" : "is-warn")}
              onClick={() => onVerify && onVerify(contact)}>
              <Icon name="lock" size={13} />
              <span>
                {contact.transport === "relay"
                  ? t("End-to-end encrypted — the relay can't read messages, but sees both IP addresses.")
                  : t("End-to-end encrypted.")}{" "}
                {codeChecked
                  ? <span className="e2e-ok">{t("Safety code verified.")}</span>
                  : contact.trust === "verified"
                    ? <span className="e2e-action">{t("Key accepted automatically. Safety code not compared.")}</span>
                  : online
                    ? <span className="e2e-action">{t("Compare safety codes.")}</span>
                    : <span className="e2e-later">{t("You'll verify on the next connection.")}</span>}
              </span>
            </button>
          )}
          {messageCount > shown && (
            <button className="thread-more" onClick={showEarlier}>
              {t("Show earlier messages ({n} more)", { n: messageCount - shown })}
            </button>
          )}
          {visible.map(({ m, sep, key, pos }) => (
            <div key={key}>
              {sep && (
                <DaySeparator day={sep} />
              )}
              <MessageItem m={m} preview={m.id ? previews[m.id] : null} pos={pos} peerName={contact.name}
                onOpen={openFile} onReveal={revealFile} online={online}
                onSendQueued={onSendQueued} onDiscardQueued={onDiscardQueued} />
            </div>
          ))}
        </div>
      </div>

      {newBelow && (
        <button className="new-below" onClick={toBottom}>
          <Icon name="arrowDown" size={14} /> {t("New messages")}
        </button>
      )}

      <TransferBar transfers={transfers} onAccept={onAcceptTransfer} onDecline={onDeclineTransfer} onCancel={onCancelTransfer} />

      {online && !blocked && contact.awaitingPeer && (
        // Accepted on this side only: they may still be comparing the code.
        // Writing is fine — a refusal puts the text back in the queue — but
        // the conversation must not read as both sides verified.
        <div className="composer has-composer">
          <div className="composer-notice" role="status">
            <span className="composer-notice-txt">
              {t("Waiting for {name} to check your safety code. What you write is delivered once they accept.", { name: contact.name })}
            </span>
          </div>
        </div>
      )}

      {blocked && !online && !hosting && (
        <div className="composer">
          <div className="composer-notice" role="status">
            <span className="composer-notice-txt">
              {t("You blocked {name}. Their connections are refused without asking you, and nothing can be sent to them.", { name: contact.name })}
            </span>
            {onUnblock && (
              <span className="composer-notice-actions">
                <Button size="sm" variant="ghost" icon="check" onClick={() => onUnblock(contact)}>{t("Unblock")}</Button>
              </span>
            )}
          </div>
        </div>
      )}

      {!blocked && !online && !hosting && (
        // Offline, one strip says so once and ends in the one thing that
        // helps: dial them back, or (with no saved address) hand them a way to
        // dial you. Above the composer for a verified peer, in its place for
        // a conversation with nobody to write to yet.
        <div className={cx("composer", canQueue && "has-composer")}>
          <div className={cx("composer-notice", redial.failed && "is-failed")} role="status">
            <span className="composer-notice-txt">
              {contact.reconnecting
                ? t("The connection to {name} was lost. Trying to get it back… What you write is sent as soon as it is.", { name: contact.name })
                : contact.state === "connecting"
                ? t(OFFLINE_NOTICE.connecting)
                : redial.failed
                  ? <>{reconnectContact?.address
                    ? t("Couldn't reach {name} at {address}. They need P2PEM open and accepting new peers — or send them your invite link.", { name: contact.name, address: reconnectContact.address })
                    : t("Couldn't reach {name}. They need P2PEM open and accepting new peers — or send them your invite link.", { name: contact.name })}{" "}
                    <span className="composer-notice-why">({redial.failed})</span></>
                  : canQueue
                    ? t("{name} is offline. What you write now waits here and is sent when you reconnect.", { name: contact.name })
                    : canRedial
                      ? t("{name} is offline. You can write again once you're connected.", { name: contact.name })
                      : t("{name} is offline and there's no saved address to reach them. Send them your invite link so they can connect to you.", { name: contact.name })}
            </span>
            {contact.state !== "connecting" && (
              <span className="composer-notice-actions">
                {canRedial && (
                  <Button size="sm" icon="refresh" disabled={redial.busy} onClick={doReconnect}>
                    {redial.busy ? t("Connecting…") : redial.failed ? t("Try again") : t("Reconnect")}
                  </Button>
                )}
                {(!canRedial || redial.failed) && (
                  <Button size="sm" variant="ghost" icon="link" onClick={copyInvite}>{t("Copy invite link")}</Button>
                )}
              </span>
            )}
          </div>
        </div>
      )}

      {writable && <Composer key={contact.id} contact={contact} online={online}
        clipTitle={clipTitle} clipDisabled={!online || sending} onSend={onSend} onSendFile={onSendFile} />}

      {riskyOpen && !riskyOpen.runs && (
        <Modal open onClose={() => setRiskyOpen(null)} width={440}
          title={t("Open this file?")} icon="alert">
          <div className="creator-pane">
            <p className="creator-lead">
              {riskyOpen.kind
                ? tj("{file} is a {ext} file.", { file: <strong>{riskyOpen.filename}</strong>, ext: <code>.{riskyOpen.kind}</code> })
                : tj("{file} has no extension, so your system will guess what to open it with.", { file: <strong>{riskyOpen.filename}</strong> })}{" "}
              {t("Pictures, PDFs, text, audio and video open straight away; other kinds of file can contain code that runs when they are opened — macros, scripts, installers.")}
            </p>
            <p className="creator-lead">
              {tj("It came from {name}. Open it if you were expecting it from them.", { name: <strong>{contact.name}</strong> })}
            </p>
            <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
              <Button icon="x" onClick={() => setRiskyOpen(null)}>{t("Don't open")}</Button>
              <Button variant="danger" icon="alert" onClick={confirmRiskyOpen}>
                {t("Open anyway")}
              </Button>
            </div>
          </div>
        </Modal>
      )}
      {riskyOpen && riskyOpen.runs && (
        <Modal open onClose={() => setRiskyOpen(null)} width={440}
          title={t("This file will run as a program")} icon="alert">
          <div className="creator-pane">
            <p className="creator-lead">
              {tj("{file} is a {ext} file. Opening it doesn't show you anything — it hands it to your system to {execute}, with your account's access to your files.", {
                file: <strong>{riskyOpen.filename}</strong>,
                ext: <code>.{riskyOpen.kind}</code>,
                execute: <strong>{t("execute")}</strong>,
              })}
            </p>
            <p className="creator-lead">
              {tj("It came from {name}. Only continue if you were expecting a program from them and you trust it. If you're not sure, close this and ask them on a call.", { name: <strong>{contact.name}</strong> })}
            </p>
            <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
              <Button icon="x" variant="primary" autoFocus onClick={() => setRiskyOpen(null)}>{t("Don't open")}</Button>
              <Button variant="danger-ghost" icon="alert" onClick={confirmRiskyOpen}>
                {t("Run it anyway")}
              </Button>
            </div>
          </div>
        </Modal>
      )}
    </div>
  );
}
