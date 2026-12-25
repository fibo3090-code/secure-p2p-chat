import { useEffect, useState } from "react";
import { Icon } from "../lib/Icon.jsx";
import { subscribe, dismiss } from "../lib/toast.js";
import { useT } from "../i18n/I18n.jsx";

const ICON = { error: "alert", warning: "shieldAlert", success: "check", info: "shieldCheck" };

export function Toasts() {
  const { t: tr } = useT();
  const [list, setList] = useState([]);
  useEffect(() => subscribe(setList), []);
  // Toasts are the app's only channel for errors — "not delivered", "fingerprint
  // verification required", "transfer interrupted". Without a live region a
  // screen-reader user is told none of it and the message is gone in four
  // seconds. Errors and warnings are `assertive` (interrupt: something failed,
  // or is about to matter); success and info are `polite` (wait for a pause). They are split into two regions
  // because a region's politeness is fixed per element.
  const urgent = (t) => t.level === "error" || t.level === "warning";
  const errors = list.filter(urgent);
  const rest = list.filter((t) => !urgent(t));
  // Most messages already end with a full stop; the label adds its own.
  const said = (t) => ({ message: String(t.message).replace(/\.$/, "") });
  const item = (t) => (
    <button key={t.id} className={`toast toast-${t.level}`} onClick={() => dismiss(t.id)}
      aria-label={t.level === "error"
        ? tr("Error: {message}. Activate to dismiss.", said(t))
        : t.level === "warning"
          ? tr("Warning: {message}. Activate to dismiss.", said(t))
          : tr("Notice: {message}. Activate to dismiss.", said(t))}>
      <Icon name={ICON[t.level] || "shieldCheck"} size={15} />
      <span>{t.message}</span>
    </button>
  );
  return (
    <div className="toasts">
      <div role="alert" aria-live="assertive" aria-atomic="false" className="toast-region">
        {errors.map(item)}
      </div>
      <div role="status" aria-live="polite" aria-atomic="false" className="toast-region">
        {rest.map(item)}
      </div>
    </div>
  );
}
