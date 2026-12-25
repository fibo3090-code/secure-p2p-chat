// Settings pane — identity, messaging/privacy, hosting, files, appearance, about.
// Only settings the runtime actually honors are shown; every change saves
// immediately (config persists inside the encrypted history file).
import { useEffect, useRef, useState } from "react";
import { Icon } from "../lib/Icon.jsx";
import { cx, Avatar, Button, FormError, Modal, PasswordInput, Page } from "./ui.jsx";
import { THEMES } from "../lib/themes.js";
import { TEXT_SIZES } from "../lib/textSize.js";
import { api, friendlyError } from "../lib/bridge.js";
import { toast } from "../lib/toast.js";
import { useT } from "../i18n/I18n.jsx";
import { N_, LANGUAGES, locale } from "../i18n/index.js";

// Section index for a long settings page. The subtitle used to list the
// sections as plain monospace text — a navigation bar pretending to be prose.
const SECTIONS = [
  ["set-identity", N_("Identity"), "user"],
  ["set-privacy", N_("Privacy"), "lock"],
  ["set-hosting", N_("Hosting"), "radio"],
  ["set-files", N_("Files"), "folder"],
  ["set-appearance", N_("Appearance"), "palette"],
  ["set-support", N_("Support"), "info"],
  ["set-about", N_("How it works"), "shieldCheck"],
];

function SettingsNav() {
  const { t } = useT();
  const [active, setActive] = useState(SECTIONS[0][0]);
  const navRef = useRef(null);
  useEffect(() => {
    // Highlight the section in view. jsdom has no IntersectionObserver, and a
    // static first item is a fine fallback anywhere it is missing.
    if (typeof IntersectionObserver === "undefined") return undefined;
    const root = navRef.current?.parentElement?.querySelector(".page-scroll") || null;
    const seen = new Map();
    const io = new IntersectionObserver((entries) => {
      entries.forEach((e) => seen.set(e.target.id, e.isIntersecting));
      const first = SECTIONS.find(([id]) => seen.get(id));
      if (first) setActive(first[0]);
    }, { root, rootMargin: "0px 0px -60% 0px" });
    SECTIONS.forEach(([id]) => { const el = document.getElementById(id); if (el) io.observe(el); });
    return () => io.disconnect();
  }, []);
  return (
    <nav className="set-nav" aria-label={t("Settings sections")} ref={navRef}>
      {SECTIONS.map(([id, label, icon]) => (
        <a key={id} href={`#${id}`} className={cx("set-nav-item", active === id && "is-active")}
          aria-current={active === id ? "true" : undefined}
          onClick={(e) => {
            e.preventDefault();
            setActive(id);
            const still = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
            document.getElementById(id)?.scrollIntoView({ behavior: still ? "auto" : "smooth", block: "start" });
          }}>
          <Icon name={icon} size={16} /> {t(label)}
        </a>
      ))}
    </nav>
  );
}

function Toggle({ on, onChange, label, hint }) {
  return (
    <button className={cx("set-row", "set-toggle")} onClick={() => onChange(!on)} role="switch" aria-checked={on}>
      <span className="set-row-txt">
        <span className="set-row-label">{label}</span>
        {hint && <span className="set-row-hint">{hint}</span>}
      </span>
      <span className={cx("set-switch", on && "is-on")}><span className="set-knob" /></span>
    </button>
  );
}

// Rotate the password protecting the identity file. The key inside is
// untouched, so history stays readable and contacts keep seeing the same
// fingerprint — the copy says so, because "change password" in a messenger is
// exactly the kind of action people expect to cost them their history.
function ChangePasswordDialog({ open, onClose, minLength }) {
  const { t } = useT();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);

  // Clear on every close: this component stays mounted, and leaving a typed
  // password sitting in state (and in the DOM) until the next open is exactly
  // what a password field must not do.
  useEffect(() => {
    if (open) return;
    setCurrent(""); setNext(""); setConfirm(""); setErr(""); setBusy(false);
  }, [open]);

  if (!open) return null;

  const tooShort = next.length > 0 && [...next].length < minLength;
  const mismatch = confirm.length > 0 && next !== confirm;
  const ready = current && next && next === confirm && !tooShort && !busy;

  async function submit() {
    if (!ready) return;
    setBusy(true);
    setErr("");
    try {
      await api.changePassword(current, next);
      toast(t("Password changed. Use the new one next time you unlock."), "success");
      onClose();
    } catch (e) {
      setErr(friendlyError(e));
    } finally { setBusy(false); }
  }

  return (
    <Modal open onClose={onClose} width={440} title={t("Change password")} icon="lock"
      sub={t("Re-encrypts the identity file on this device")}>
      <div className="creator-pane">
        <p className="creator-lead">
          {t("Your messages, contacts and fingerprint stay exactly as they are — only the password that unlocks this device changes. There is still no reset: if you forget the new one, the identity is gone.")}
        </p>
        {/* Labels, not placeholders: a placeholder disappears with the first
            character, leaving three identical rows of dots. */}
        <div className="onb-field">
          <label className="onb-flabel" htmlFor="chpw-current">{t("Current password")}</label>
          <PasswordInput id="chpw-current" value={current} autoFocus
            autoComplete="current-password"
            onChange={(e) => setCurrent(e.target.value)} />
        </div>
        <div className="onb-field">
          <label className="onb-flabel" htmlFor="chpw-next">{t("New password (at least {n} characters)", { n: minLength })}</label>
          <PasswordInput id="chpw-next" value={next}
            autoComplete="new-password" aria-invalid={tooShort || undefined}
            onChange={(e) => setNext(e.target.value)} />
        </div>
        <div className="onb-field">
          <label className="onb-flabel" htmlFor="chpw-repeat">{t("Repeat the new password")}</label>
          <PasswordInput id="chpw-repeat" value={confirm}
            autoComplete="new-password" aria-invalid={mismatch || undefined}
            onChange={(e) => setConfirm(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && submit()} />
        </div>
        {/* These two come and go with every keystroke, so they wait for a
            pause; a refused change interrupts. */}
        <div role="status">
          {tooShort && <div className="onb-err"><Icon name="alert" size={13} /> {t("At least {n} characters.", { n: minLength })}</div>}
          {mismatch && <div className="onb-err"><Icon name="alert" size={13} /> {t("The two new passwords don't match.")}</div>}
        </div>
        <FormError>{err}</FormError>
        <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
          <Button variant="ghost" onClick={onClose} disabled={busy}>{t("Cancel")}</Button>
          <Button icon="check" onClick={submit} disabled={!ready}>
            {busy ? t("Re-encrypting…") : t("Change password")}
          </Button>
        </div>
      </div>
    </Modal>
  );
}

// Delete everything on this device. Two guards, because this is the one action
// that destroys the identity itself and nothing can bring it back: the password
// (checked by the backend against the file on disk) and the typed word.
export const DELETE_WORD = "DELETE";

function DeleteAllDialog({ open, onClose }) {
  const { t } = useT();
  const [password, setPassword] = useState("");
  const [word, setWord] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);

  useEffect(() => {
    if (open) return;
    setPassword(""); setWord(""); setErr(""); setBusy(false); setDone(false);
  }, [open]);

  if (!open) return null;
  const ready = password && word === DELETE_WORD && !busy;

  async function submit() {
    if (!ready) return;
    setBusy(true);
    setErr("");
    try {
      await api.deleteAllData(password, word);
      // The app quits right after; this is what shows if it has not yet.
      setDone(true);
    } catch (e) {
      setErr(friendlyError(e));
    } finally { setBusy(false); }
  }

  return (
    <Modal open onClose={busy || done ? () => {} : onClose} width={460}
      title={t("Delete all data on this device")} icon="trash"
      sub={t("Identity, messages, contacts and communities")}>
      <div className="creator-pane">
        {done ? (
          <p className="creator-lead">{t("Everything has been deleted. The app is closing.")}</p>
        ) : (
          <>
            <p className="creator-lead">
              {t("This permanently deletes your identity (your keys and fingerprint), every conversation and contact, your saved communities and the diagnostics folder from this device, then closes the app. It cannot be undone, and contacts will see a new, unverified person if you start again. Files you downloaded and identity backups you exported are not touched.")}
            </p>
            <div className="onb-field">
              <label className="onb-flabel" htmlFor="wipe-pw">{t("Your password")}</label>
              <PasswordInput id="wipe-pw" value={password} autoFocus
                autoComplete="current-password"
                onChange={(e) => setPassword(e.target.value)} />
            </div>
            <div className="onb-field">
              <label className="onb-flabel" htmlFor="wipe-word">{t("Type {word} to confirm", { word: DELETE_WORD })}</label>
              <input id="wipe-word" className="input" value={word} autoComplete="off"
                onChange={(e) => setWord(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && submit()} />
            </div>
            <FormError>{err}</FormError>
            <div style={{ display: "flex", gap: 10, justifyContent: "flex-end" }}>
              <Button variant="ghost" onClick={onClose} disabled={busy}>{t("Cancel")}</Button>
              <Button variant="danger" icon="trash" onClick={submit} disabled={!ready}>
                {busy ? t("Deleting…") : t("Delete everything")}
              </Button>
            </div>
          </>
        )}
      </div>
    </Modal>
  );
}

/// Run `change` (which reflows the page, like a new text size) and scroll so
/// that `el` stays where it was on screen. Everything above it grows with the
/// text, so without this the button just clicked slid out of view.
function keepInPlace(el, change) {
  const before = el.getBoundingClientRect().top;
  change();
  const fix = () => {
    if (!el.isConnected) return;
    let p = el.parentElement;
    while (p && !(p.scrollHeight > p.clientHeight && /(auto|scroll)/.test(getComputedStyle(p).overflowY))) p = p.parentElement;
    const box = p || document.scrollingElement || document.documentElement;
    // The text size is a CSS zoom on the document, and engines disagree on
    // whether a rect and scrollTop are measured before or after it. Correct,
    // measure again, and stop once it holds.
    const zoom = parseFloat(document.documentElement.style.zoom) || 1;
    for (let i = 0; i < 4; i++) {
      const delta = el.getBoundingClientRect().top - before;
      if (Math.abs(delta) < 2) break;
      const prev = box.scrollTop;
      box.scrollTop += delta / zoom;
      if (box.scrollTop === prev) break;
    }
  };
  // After React commits and the browser lays out the new size.
  requestAnimationFrame(() => requestAnimationFrame(fix));
}

export function Settings({ identity, theme, setTheme, onIdentityChanged, textSize = "default", setTextSize = () => {} }) {
  const { t, lang, setLanguage } = useT();
  const [s, setS] = useState(null);
  const [portDraft, setPortDraft] = useState("");
  const [nameDraft, setNameDraft] = useState(identity?.name || "");
  const [pwOpen, setPwOpen] = useState(false);
  const [wipeOpen, setWipeOpen] = useState(false);

  useEffect(() => {
    api.getSettings().then((v) => { setS(v); setPortDraft(String(v.listen_port)); }).catch(() => {});
  }, []);
  useEffect(() => { setNameDraft(identity?.name || ""); }, [identity?.name]);

  async function commitName() {
    const name = nameDraft.trim();
    if (!name || name === identity?.name) { setNameDraft(identity?.name || ""); return; }
    try {
      await api.setDisplayName(name);
      toast(t("Display name updated."), "success");
      onIdentityChanged && onIdentityChanged();
    } catch (e) { toast(friendlyError(e), "error"); setNameDraft(identity?.name || ""); }
  }

  // Apply one field and save; roll back the UI if the bridge rejects it.
  async function apply(patch) {
    const next = { ...s, ...patch };
    setS(next);
    try {
      await api.updateSettings({
        enable_notifications: next.enable_notifications,
        enable_typing_indicators: next.enable_typing_indicators,
        auto_host_on_startup: next.auto_host_on_startup,
        listen_port: next.listen_port,
        enable_upnp: next.enable_upnp,
        auto_accept_files: next.auto_accept_files,
        auto_connect: next.auto_connect,
        enable_mdns: next.enable_mdns,
        hide_address_on_relay: next.hide_address_on_relay,
        notification_content: next.notification_content,
      });
    } catch (e) { toast(friendlyError(e), "error"); setS(s); }
  }

  function commitPort() {
    const port = Number(portDraft);
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      toast(t("Port must be a number between 1 and 65535."), "error");
      setPortDraft(String(s.listen_port));
      return;
    }
    if (port !== s.listen_port) apply({ listen_port: port });
  }

  const backedUp = !!s?.identity_backed_up_at;

  async function changeDownloadDir() {
    try {
      const dir = await api.pickDownloadDir();
      if (dir) { setS((cur) => ({ ...cur, download_dir: dir })); toast(t("Download folder updated."), "success"); }
    } catch (e) { toast(friendlyError(e), "error"); }
  }

  return (
    <Page title={t("Settings")} bodyClass="set-layout" nav={<SettingsNav />}
      sub={t("Changes save as you make them.")}>
      <div className="set-scroll">
        <section className="set-block" id="set-identity" aria-labelledby="set-identity-h">
          <h2 className="set-h" id="set-identity-h">{t("Your identity")}</h2>
          {/* One identity card: who you are to others, the key that proves it,
              and what that means — instead of a card, a loose caption and a
              wrapped hex block. */}
          <div className="id-card">
            <div className="set-id">
              <Avatar name={identity?.name} size={48} />
              <div className="set-id-main">
                <input className="set-id-name-input" value={nameDraft} maxLength={48}
                  aria-label={t("Display name")} title={t("Click to rename")}
                  onChange={(e) => setNameDraft(e.target.value)}
                  onBlur={commitName}
                  onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
                <div className="set-id-fprow">
                  <span className="set-id-fplabel">{t("Fingerprint")}</span>
                  <code className="set-id-fp" title={identity?.fingerprint || ""}>
                    {(identity?.fingerprint || "").replace(/(.{4})/g, "$1 ").trim()}
                  </code>
                  <button className="set-id-copy" aria-label={t("Copy your fingerprint")} title={t("Copy")}
                    onClick={() => navigator.clipboard?.writeText(identity?.fingerprint || "")
                      .then(() => toast(t("Fingerprint copied"), "success"))
                      .catch(() => toast(t("Could not copy"), "error"))}>
                    <Icon name="copy" size={14} />
                  </button>
                </div>
              </div>
            </div>
            <p className="set-id-foot">
              {t("Your name goes into the invite links you share. Your keys are stored encrypted on this device and never leave it.")}
            </p>
          </div>
          {/* Losing the identity file is the one failure this app cannot undo,
              so the row states plainly whether a backup exists rather than
              offering an Export button with no indication either way. */}
          <div className={cx("set-row", !backedUp && "is-warn")}>
            <span className="set-row-txt">
              <span className="set-row-label">
                {t("Identity backup")}
                {s && (backedUp
                  ? <span className="set-badge is-ok">{t("Backed up")}</span>
                  : <span className="set-badge is-warn">{t("Never backed up")}</span>)}
              </span>
              <span className="set-row-hint">
                {backedUp
                  ? t("Last saved {when}. Save a fresh copy if you have changed devices.", { when: new Date(s.identity_backed_up_at).toLocaleString(locale()) })
                  : t("Save an encrypted copy of your identity file (your keys — not your message history). Without it (and your password), a lost disk means a lost identity — there is no reset.")}
              </span>
            </span>
            <button className="set-change" onClick={async () => {
              try {
                const dest = await api.exportIdentity();
                if (dest) {
                  toast(t("Backup saved to {path}", { path: dest }), "success");
                  api.getSettings().then(setS).catch(() => {});
                }
              } catch (e) { toast(friendlyError(e), "error"); }
            }}>
              <Icon name="copy" size={14} /> {backedUp ? t("Export again") : t("Export now")}
            </button>
          </div>
          {/* A security product with no way to rotate its one password is a gap
              users notice — and a leaked or shoulder-surfed password is exactly
              the moment someone goes looking for this. */}
          <div className="set-row">
            <span className="set-row-txt">
              <span className="set-row-label">{t("Password")}</span>
              <span className="set-row-hint">
                {t("Unlocks this device's identity file. Changing it re-encrypts the file — your messages, contacts and fingerprint are unaffected.")}
              </span>
            </span>
            <button className="set-change" onClick={() => setPwOpen(true)}>
              <Icon name="lock" size={14} /> {t("Change")}
            </button>
          </div>
        </section>

        <ChangePasswordDialog open={pwOpen} onClose={() => setPwOpen(false)}
          minLength={identity?.min_password_len ?? 12} />

        {s && (
          <>
            <section className="set-block" id="set-privacy" aria-labelledby="set-privacy-h">
              <h2 className="set-h" id="set-privacy-h">{t("Messaging & privacy")}</h2>
              <Toggle label={t("Desktop notifications")} hint={t("Notify when a message arrives in the background")}
                on={s.enable_notifications} onChange={(v) => apply({ enable_notifications: v })} />
              {s.enable_notifications && (
                <div className="set-row">
                  <span className="set-row-txt">
                    <label className="set-row-label" htmlFor="notif-content">{t("What notifications show")}</label>
                    <span className="set-row-hint" id="notif-content-hint">
                      {t("Notifications are kept by your system and can appear on the lock screen, outside the app's encryption.")}
                    </span>
                  </span>
                  <select id="notif-content" className="select" aria-describedby="notif-content-hint"
                    value={s.notification_content || "sender_only"}
                    onChange={(e) => apply({ notification_content: e.target.value })}>
                    <option value="sender_only">{t("Who wrote — not the message")}</option>
                    <option value="hidden">{t("Nothing — just “New message”")}</option>
                    <option value="full">{t("Who wrote and the message")}</option>
                  </select>
                </div>
              )}
              <Toggle label={t("Send typing indicators")} hint={t("Peers can see when you are typing (they see nothing when off)")}
                on={s.enable_typing_indicators} onChange={(v) => apply({ enable_typing_indicators: v })} />
            </section>

            <section className="set-block" id="set-hosting" aria-labelledby="set-hosting-h">
              <h2 className="set-h" id="set-hosting-h">{t("Hosting")}</h2>
              <Toggle label={t("Host automatically on startup")} hint={t("Start listening for peers as soon as the app unlocks")}
                on={s.auto_host_on_startup} onChange={(v) => apply({ auto_host_on_startup: v })} />
              <Toggle label={t("UPnP port mapping")} hint={t("Ask the router to make the host reachable from the internet; the external address goes into your invite")}
                on={s.enable_upnp} onChange={(v) => apply({ enable_upnp: v })} />
              <Toggle label={t("Reconnect contacts on startup")} hint={t("Dial your saved contacts automatically after unlock")}
                on={s.auto_connect} onChange={(v) => apply({ auto_connect: v })} />
              <Toggle label={t("LAN peer discovery (mDNS)")} hint={t("Find nearby peers and advertise yourself on the local network — reveals your name and fingerprint on the LAN")}
                on={s.enable_mdns} onChange={(v) => apply({ enable_mdns: v })} />
              <Toggle label={t("Hide my IP address behind relays")} hint={t("When a relay is used, everything goes through it, and the other person never sees your address. Slower. Without a relay, they always see it.")}
                on={s.hide_address_on_relay} onChange={(v) => apply({ hide_address_on_relay: v })} />
              <div className="set-row">
                <span className="set-row-txt">
                  <span className="set-row-label">{t("Listening port")}</span>
                  <span className="set-row-hint">{t("Used when hosting (default 12345)")}</span>
                </span>
                <input className="set-port mono" value={portDraft} inputMode="numeric" aria-label={t("Listening port")}
                  onChange={(e) => setPortDraft(e.target.value)}
                  onBlur={commitPort}
                  onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
              </div>
            </section>

            <section className="set-block" id="set-files" aria-labelledby="set-files-h">
              <h2 className="set-h" id="set-files-h">{t("Files")}</h2>
              <Toggle label={t("Auto-accept incoming files")} hint={t("When off, each incoming file must be accepted in the conversation before it is saved")}
                on={s.auto_accept_files} onChange={(v) => apply({ auto_accept_files: v })} />
              <div className="set-row">
                <span className="set-row-txt">
                  <span className="set-row-label">{t("Download folder")}</span>
                  <span className="set-row-hint set-path">{s.download_dir}</span>
                </span>
                <button className="set-change" onClick={changeDownloadDir}>
                  <Icon name="folder" size={14} /> {t("Change")}
                </button>
              </div>
            </section>
          </>
        )}

        <section className="set-block" id="set-appearance" aria-labelledby="set-appearance-h">
          <h2 className="set-h" id="set-appearance-h">{t("Appearance")}</h2>
          <div className="set-row set-textsize">
            <span className="set-row-txt">
              <span className="set-row-label" id="lang-l">{t("Language")}</span>
              <span className="set-row-hint">{t("The language of the app's interface.")}</span>
            </span>
            <div className="seg seg-inline" role="group" aria-labelledby="lang-l">
              {LANGUAGES.map((l) => (
                <button key={l.id} aria-pressed={lang === l.id} lang={l.id}
                  className={cx("seg-btn", lang === l.id && "is-active")}
                  onClick={() => setLanguage(l.id)}>{l.label}</button>
              ))}
            </div>
          </div>
          <div className="set-themes" role="group" aria-label={t("Theme")}>
            {THEMES.map((th) => (
              <button key={th.id} aria-pressed={theme === th.id}
                className={cx("set-theme", theme === th.id && "is-active")} onClick={() => setTheme(th.id)}>
                <span className="set-theme-dot" style={{ background: `linear-gradient(135deg, ${th.bg} 50%, ${th.swatch} 50%)` }} />
                {t(th.label)}
                {theme === th.id && <Icon name="check" size={15} />}
              </button>
            ))}
          </div>
          <div className="set-row set-textsize">
            <span className="set-row-txt">
              <span className="set-row-label" id="textsize-l">{t("Text size")}</span>
              <span className="set-row-hint">{t("Ctrl + and Ctrl − change it too.")}</span>
            </span>
            <div className="seg seg-inline" role="group" aria-labelledby="textsize-l">
              {TEXT_SIZES.map((ts) => (
                <button key={ts.id} aria-pressed={textSize === ts.id}
                  className={cx("seg-btn", textSize === ts.id && "is-active")}
                  onClick={(e) => keepInPlace(e.currentTarget, () => setTextSize(ts.id))}>{t(ts.label)}</button>
              ))}
            </div>
          </div>
        </section>

        <section className="set-block" id="set-support" aria-labelledby="set-support-h">
          <h2 className="set-h" id="set-support-h">{t("Support")}</h2>
          <div className="set-row">
            <span className="set-row-txt">
              <span className="set-row-label">{t("Export diagnostics")}</span>
              <span className="set-row-hint">{t("A bundle with app state metadata and config — never keys or message content. Useful when reporting a bug.")}</span>
            </span>
            <button className="set-change" onClick={async () => {
              try { const p = await api.exportDiagnostics(); toast(t("Diagnostics exported to {path}", { path: p }), "success"); }
              catch (e) { toast(friendlyError(e), "error"); }
            }}>
              <Icon name="file" size={14} /> {t("Export")}
            </button>
          </div>
          <div className="set-row">
            <span className="set-row-txt">
              <span className="set-row-label">{t("Data folder")}</span>
              <span className="set-row-hint">{t("Where your identity, encrypted history and diagnostics live")}</span>
            </span>
            <button className="set-change" onClick={async () => {
              try { await api.openDataDir(); } catch (e) { toast(friendlyError(e), "error"); }
            }}>
              <Icon name="folder" size={14} /> {t("Open")}
            </button>
          </div>
          <div className="set-row is-warn">
            <span className="set-row-txt">
              <span className="set-row-label">{t("Delete all data")}</span>
              <span className="set-row-hint">
                {t("Remove your identity, history, contacts and saved communities from this device and close the app. Use this before giving the device away.")}
              </span>
            </span>
            <button className="set-change" onClick={() => setWipeOpen(true)}>
              <Icon name="trash" size={14} /> {t("Delete…")}
            </button>
          </div>
        </section>
        <DeleteAllDialog open={wipeOpen} onClose={() => setWipeOpen(false)} />

        <section className="set-block" id="set-about" aria-labelledby="set-about-h">
          <h2 className="set-h" id="set-about-h">{t("How P2PEM works")}</h2>
          <div className="set-note">
            {t("P2PEM is an encrypted peer-to-peer messenger: conversations go directly between you and your peer (or through a blind relay that only forwards bytes), end-to-end encrypted with forward secrecy. There is no account and no central server holding your messages.")}
          </div>
          <div className="set-note">
            <strong>{t("Connecting:")}</strong>{" "}
            {t("one side hosts (or opens a relay session) and shares an address, invite link, or relay token; the other side dials it. With LAN discovery enabled, nearby peers appear automatically in the connect pane.")}
          </div>
          <div className="set-note">
            <strong>{t("Trust:")}</strong>{" "}
            {t("the first time you talk to someone, compare the short verification code (six digits + three emoji) over another channel — a call or in person — before accepting. If it matches on both ends, nobody is in the middle; the app then remembers that fingerprint and warns you if it ever changes. Under your messages, ✓ means sent and ✓✓ means their device confirmed receipt.")}
          </div>
        </section>
      </div>
    </Page>
  );
}
