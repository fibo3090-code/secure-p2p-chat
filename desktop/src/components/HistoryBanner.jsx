// Shown when the history file on disk exists but could not be read, or when it
// can no longer be written.
//
// Unwritable (`save_error`): everything said since the last good save is only in
// memory. There is nothing to click — the app keeps retrying and the banner goes
// away when a save succeeds — but the user must know before they quit, and a
// close is held back once (`close_warned`) to tell them.
//
// Unreadable (`error`): the backend refuses to save while this is the case (saving would replace the
// unreadable file — every conversation, contact and trust decision — with the
// empty state the failed load left behind). This banner is how the user finds
// out, and the one place they can choose to start over: the old file is moved
// aside under a new name, never deleted.
import { useState } from "react";
import { Icon } from "../lib/Icon.jsx";
import { friendlyError } from "../lib/bridge.js";
import { useT } from "../i18n/I18n.jsx";

export function HistoryBanner({ issue, onSetAside }) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [confirming, setConfirming] = useState(false);

  async function setAside() {
    setBusy(true);
    setErr("");
    try {
      await onSetAside();
    } catch (e) {
      setErr(friendlyError(e));
    } finally {
      setBusy(false);
    }
  }

  if (!issue.error) {
    return (
      <div className="history-banner" role="alert">
        <Icon name="alert" size={16} />
        <div className="history-banner-body">
          <strong>{t("Your messages are not being saved.")}</strong>{" "}
          {t("The history file can't be written, so new messages and changes will be lost when the app closes. Free some disk space, or check that the folder is not read-only: the app keeps trying, and this notice goes away once it works.")}
          {issue.close_warned && (
            <>{" "}<strong>{t("Close the window again to quit without saving.")}</strong></>
          )}
          <div className="history-banner-detail">
            <code>{issue.path}</code> — {friendlyError(issue.save_error)}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="history-banner" role="alert">
      <Icon name="alert" size={16} />
      <div className="history-banner-body">
        <strong>{t("Your message history could not be read.")}</strong>{" "}
        {t("It has not been changed, and nothing is being saved over it — new messages from this session will not be kept until you decide.")}
        {" "}{t("This usually means the file was written by a newer version of the app, or it was not fully downloaded from a cloud folder. Installing the newer version again, or making the file available offline, will bring it back.")}
        <div className="history-banner-detail">
          <code>{issue.path}</code> — {friendlyError(issue.error)}
        </div>
        {err && <div className="history-banner-err">{err}</div>}
      </div>
      {confirming ? (
        <div className="history-banner-actions">
          <span>{t("Start a new, empty history? The unreadable file is kept, renamed.")}</span>
          <button className="tb-btn" disabled={busy} onClick={setAside}>
            {busy ? t("Moving…") : t("Yes, start new")}
          </button>
          <button className="tb-btn" disabled={busy} onClick={() => setConfirming(false)}>{t("Cancel")}</button>
        </div>
      ) : (
        <div className="history-banner-actions">
          <button className="tb-btn" onClick={() => setConfirming(true)}>
            {t("Start a new history…")}
          </button>
        </div>
      )}
    </div>
  );
}
