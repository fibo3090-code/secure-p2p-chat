// How reachable you are, in one place. Listening used to be dressed up as a
// conversation ("Listening :12345" in the chat list, with a header, an info
// button and a menu), while the gate that refuses new peers was a separate
// switch at the bottom of the rail — two controls for one idea, and a socket
// impersonating a person. This is one status under the Chats title: what the
// state is, and a popover with the addresses to share and the two actions.
import { useEffect, useRef, useState } from "react";
import { Icon } from "../lib/Icon.jsx";
import { api, friendlyError } from "../lib/bridge.js";
import { toast } from "../lib/toast.js";
import { cx, Button } from "./ui.jsx";
import { useT } from "../i18n/I18n.jsx";

/**
 * @param listeners   host placeholder conversations (each is a live listener)
 * @param locked      true when new peers are refused
 * @param connected   number of live sessions
 */
export function Reachability({ listeners = [], locked, connected = 0, onToggleLock, onStopListening, onChanged }) {
  const { t, tn } = useT();
  const [open, setOpen] = useState(false);
  const [addr, setAddr] = useState(null);
  const [invite, setInvite] = useState("");
  const [busy, setBusy] = useState(false);
  const ref = useRef(null);
  const listening = listeners.length > 0;

  useEffect(() => {
    if (!open) return undefined;
    let live = true;
    api.myAddresses().then((a) => live && setAddr(a)).catch(() => {});
    api.myInviteLink().then((l) => live && setInvite(l || "")).catch(() => {});
    const onDown = (e) => { if (ref.current && !ref.current.contains(e.target)) setOpen(false); };
    const onKey = (e) => { if (e.key === "Escape") setOpen(false); };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => { live = false; window.removeEventListener("mousedown", onDown); window.removeEventListener("keydown", onKey); };
  }, [open]);

  // `done` is the whole, translated confirmation ("Address copied").
  const copy = (text, done) => navigator.clipboard?.writeText(text)
    .then(() => toast(done, "success"))
    .catch(() => toast(t("Could not copy"), "error"));

  async function startListening() {
    setBusy(true);
    try {
      const s = await api.getSettings();
      await api.startHost(s?.listen_port || 12345, "");
      toast(t("Listening for peers"), "success");
      onChanged && onChanged();
    } catch (e) { toast(friendlyError(e), "error"); }
    finally { setBusy(false); }
  }

  // One word for the state, one for the count. Neutral colours: being open to
  // new peers is the *more exposed* state, so it is never painted as "good".
  const state = locked ? t("Closed to new peers") : listening ? t("Listening") : t("Not listening");
  const lines = [
    addr?.local && { label: t("On this network"), copyLabel: t("Copy on this network address"), value: addr.local },
    addr?.external && { label: t("Over the internet"), copyLabel: t("Copy over the internet address"), value: addr.external },
  ].filter(Boolean);

  return (
    <div className="reach" ref={ref}>
      <button className={cx("reach-btn", locked && "is-closed", listening && !locked && "is-listening")}
        aria-haspopup="dialog" aria-expanded={open} onClick={() => setOpen((o) => !o)}
        aria-label={t("{n} connected. {state}. Show how others can reach you.", { n: connected, state })}>
        {connected > 0 && <><span className="reach-dot is-live" aria-hidden="true" />{tn(connected, "{n} connected", "{n} connected")}<span className="reach-sep" aria-hidden="true">·</span></>}
        {locked ? <Icon name="ban" size={12} /> : listening ? <Icon name="radio" size={12} /> : null}
        <span>{state}</span>
        <Icon name="chevronDown" size={12} />
      </button>
      {open && (
        <div className="reach-pop" role="dialog" aria-label={t("Reachability")}>
          <div className="reach-pop-h">{listening ? t("Others can reach you at") : t("You're not listening")}</div>
          {listening ? (
            lines.length ? lines.map((l) => (
              <div key={l.label} className="reach-addr">
                <span className="reach-addr-l">{l.label}</span>
                <code className="reach-addr-v">{l.value}</code>
                <button className="reach-copy" onClick={() => copy(l.value, t("Address copied"))}
                  aria-label={l.copyLabel}><Icon name="copy" size={13} /></button>
              </div>
            )) : <p className="reach-p">{t("Looking up your address…")}</p>
          ) : (
            <p className="reach-p">{t("Start listening so someone can dial you, or send them your invite link.")}</p>
          )}
          {invite && (
            <Button size="sm" variant="ghost" icon="link" onClick={() => copy(invite, t("Invite link copied"))}>{t("Copy invite link")}</Button>
          )}
          <label className="reach-toggle">
            <span>
              <span className="reach-toggle-l">{t("Accept new peers")}</span>
              <span className="reach-toggle-h">{locked
                ? t("Off: anyone new is refused. Existing conversations keep working.")
                : t("On: anyone with your address or invite link can ask to connect. You check each one first.")}</span>
            </span>
            <input type="checkbox" role="switch" checked={!locked}
              onChange={() => onToggleLock && onToggleLock()} />
            <span className="reach-switch" aria-hidden="true" />
          </label>
          <div className="reach-actions">
            {listening
              ? <Button size="sm" variant="danger-ghost" icon="x" onClick={() => { setOpen(false); listeners.forEach((l) => onStopListening && onStopListening(l)); }}>{t("Stop listening")}</Button>
              : <Button size="sm" icon="radio" disabled={busy} onClick={startListening}>{t("Start listening")}</Button>}
          </div>
        </div>
      )}
    </div>
  );
}
