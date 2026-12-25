// Community governance surfaces: the Drive panel (shared files + quota), the
// audit log, and the channel-access dialog.
//
// Advisory only: the server enforces every rule; hiding a control just avoids
// offering a button that will be refused.
import { useMemo, useState } from "react";
import { Icon } from "../lib/Icon.jsx";
import { cx, Button, ConfirmDialog, Input, Modal } from "./ui.jsx";
import { api, friendlyError } from "../lib/bridge.js";
import { fmtBytes } from "../lib/format.js";
import { localizeBackend } from "../lib/backendText.js";
import { toast } from "../lib/toast.js";
import { useT } from "../i18n/I18n.jsx";
import { N_, locale } from "../i18n/index.js";

export const ROLES = ["guest", "member", "admin"];

/// Display names for roles; the ids are the wire values and stay English.
export const ROLE_LABEL = { guest: N_("guest"), member: N_("member"), admin: N_("admin"), owner: N_("owner") };

export const KINDS = [
  { id: "public", label: N_("Public"), hint: N_("Everyone who joined can read and post.") },
  { id: "private", label: N_("Private"), hint: N_("Only the members you pick can see it at all.") },
  { id: "locked", label: N_("Locked"), hint: N_("Frozen: everyone can read the history, nobody but an admin can add to it.") },
  { id: "announce", label: N_("Announce"), hint: N_("An announcement feed: everyone can read, only admins can post.") },
];

const KIND_ICON = { public: "hash", private: "lock", locked: "lock", announce: "megaphone" };

/// Icon name for a channel kind, falling back to the plain hash.
export function kindIcon(kind) {
  return KIND_ICON[kind] || "hash";
}

function fmtDate(ms) {
  if (!ms) return "";
  const d = new Date(Number(ms));
  return d.toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" });
}

/// The Drive: every file the member may see, with who shared it and where.
export function DrivePanel({ server, onDownload, onDelete, onShare, onPermissions, downloading }) {
  const { t, tn } = useT();
  const [deleting, setDeleting] = useState(null); // the share whose removal is being confirmed
  const files = server?.files || [];
  const quota = server?.quota;

  // Quota is reported in distinct bytes: sharing one file into three channels
  // costs its size once, which is also what freeing it requires undoing.
  const pct = quota?.limit ? Math.min(100, (quota.used / quota.limit) * 100) : null;

  return (
    <div className="drive-pane">
      <div className="drive-head">
        <div>
          <div className="drive-title">{t("Shared files")}</div>
          <div className="drive-sub">
            {files.length === 0
              ? t("Nothing has been shared here yet.")
              : tn(files.length, "{n} file you can see.", "{n} files you can see.")}
          </div>
        </div>
        {quota && (
          <div className="drive-quota" title={
            (quota.limit
              ? t("You are using {used} of {limit}.", { used: fmtBytes(quota.used), limit: fmtBytes(quota.limit) })
              : t("You are using {used} (no personal limit).", { used: fmtBytes(quota.used) }))
            + " " + t("This server holds {used} of {limit}.", { used: fmtBytes(quota.server_used), limit: fmtBytes(quota.server_limit) })
          }>
            <div className="drive-quota-l">
              {quota.limit
                ? t("{used} of {limit} used", { used: fmtBytes(quota.used), limit: fmtBytes(quota.limit) })
                : t("{used} used · no personal limit", { used: fmtBytes(quota.used) })}
            </div>
            {pct != null && (
              <div className="drive-bar"><span style={{ width: `${pct}%` }} /></div>
            )}
            <div className="drive-quota-s">
              {t("Server: {used} / {limit}", { used: fmtBytes(quota.server_used), limit: fmtBytes(quota.server_limit) })}
            </div>
          </div>
        )}
      </div>

      {files.length > 0 && (
        <div className="drive-list">
          {files.map((f) => {
            const key = `${f.hash}|${f.location}`;
            return (
              <div className="drive-row" key={key}>
                <span className="drive-ic"><Icon name="file" size={16} /></span>
                <div className="drive-meta">
                  <div className="drive-name">{f.name}</div>
                  <div className="drive-sub2">
                    {fmtBytes(f.size)}
                    <span className="chat-dot">·</span>
                    {f.uploader_name}
                    <span className="chat-dot">·</span>
                    {f.location_name}
                    <span className="chat-dot">·</span>
                    {fmtDate(f.shared_at)}
                  </div>
                </div>
                {f.can_download && (
                  <button className="drive-act" title={t("Download {name}", { name: f.name })} aria-label={t("Download {name}", { name: f.name })}
                    disabled={!!downloading?.[f.hash]}
                    onClick={() => onDownload(f)}>
                    <Icon name={downloading?.[f.hash] ? "clock" : "download"} size={15} />
                  </button>
                )}
                {f.can_share && (
                  <button className="drive-act"
                    title={t("Share {name} somewhere else — the file is stored once, so this costs nothing", { name: f.name })}
                    onClick={() => onShare(f)}>
                    <Icon name="swap" size={15} />
                  </button>
                )}
                {f.can_delete && (
                  <button className="drive-act"
                    title={t("Choose who can use {name}", { name: f.name })} aria-label={t("Choose who can use {name}", { name: f.name })}
                    onClick={() => onPermissions(f)}>
                    <Icon name="key" size={15} />
                  </button>
                )}
                {f.can_delete && (
                  <button className="drive-act drive-del" title={t("Delete {name}", { name: f.name })} aria-label={t("Delete {name}", { name: f.name })}
                    onClick={() => setDeleting(f)}>
                    <Icon name="trash" size={15} />
                  </button>
                )}
              </div>
            );
          })}
        </div>
      )}
      {deleting && (
        <ConfirmDialog title={t("Delete this file")} confirmLabel={t("Delete")}
          onClose={() => setDeleting(null)} onConfirm={() => onDelete(deleting)}>
          {t("{name} can no longer be downloaded from here. It stays listed in the conversation. This can't be undone.", { name: deleting.name })}
        </ConfirmDialog>
      )}
    </div>
  );
}

/// What an entry of the activity log is about; the ids are wire values.
const AUDIT_LABEL = {
  role: N_("Role"), channel: N_("Channel"), file: N_("File"), retention: N_("Clean-up"),
  member: N_("Moderation"), message: N_("Moderation"),
};

/// The audit log: who did what, newest first. Admins only — the server refuses
/// the request for anyone else, so this pane is not offered to them.
function auditLabel(action, t) {
  const label = AUDIT_LABEL[String(action).split(".")[0]];
  return label ? t(label) : action;
}

export function AuditPanel({ server }) {
  const { t } = useT();
  const entries = server?.audit || [];
  const run = (ask) => ask().catch((e) => toast(friendlyError(e), "error"));
  return (
    <div className="drive-pane">
      <div className="drive-head">
        <div>
          <div className="drive-title">{t("Activity log")}</div>
          <div className="drive-sub">
            {entries.length === 0
              ? t("No administrative actions have been recorded yet.")
              : t("What admins did to members, channels, and other people's messages and files.")}
          </div>
        </div>
        <Button size="sm" variant="ghost" icon="users" onClick={() => run(() => api.partyRefreshBanned(server.id))}>
          {t("Banned members")}
        </Button>
      </div>
      {server?.banned && (
        <div className="drive-list">
          {server.banned.length === 0 && <div className="audit-row">{t("Nobody is banned.")}</div>}
          {server.banned.map((m) => (
            <div className="audit-row" key={m.id}>
              <span className="audit-who">{m.username}</span>
              <span className="audit-what" />
              <Button size="sm" variant="ghost" onClick={() => run(() => api.partyUnban(server.id, m.id))}>{t("Lift the ban")}</Button>
            </div>
          ))}
        </div>
      )}
      {entries.length > 0 && (
        <div className="drive-list">
          {entries.map((e, i) => (
            <div className="audit-row" key={i}>
              <span className="audit-when mono">{fmtDate(e.at)}</span>
              <span className="audit-who">{e.actor_name}</span>
              <span className="audit-what">{localizeBackend(e.detail) ?? e.detail}</span>
              <span className="audit-tag">{auditLabel(e.action, t)}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/// Create a channel, or change an existing one's access. `channel` is null when
/// creating. Private membership is only asked for when it is what decides access.
export function ChannelAccessDialog({ server, channel, onClose, onSubmit }) {
  const { t } = useT();
  const editing = !!channel;
  const [name, setName] = useState(channel?.name || "");
  const [kind, setKind] = useState(channel?.kind || "public");
  const [picked, setPicked] = useState(() => new Set(channel?.members || []));
  const [busy, setBusy] = useState(false);

  const others = useMemo(
    () => (server?.members || []).filter((m) => !m.is_me),
    [server],
  );
  const hint = t(KINDS.find((k) => k.id === kind)?.hint || "");

  function toggle(id) {
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id); else next.add(id);
      return next;
    });
  }

  async function submit() {
    if (!editing && !name.trim()) return;
    setBusy(true);
    try {
      await onSubmit({ name: name.trim(), kind, members: [...picked] });
      onClose();
    } finally { setBusy(false); }
  }

  return (
    <Modal open onClose={onClose} width={480}
      icon={kindIcon(kind)}
      title={editing ? t("Access for #{name}", { name: channel.name }) : t("New channel")}
      sub={editing
        ? t("Changing this takes effect immediately for everyone.")
        : t("Channels keep their history on the server.")}>
      <div className="creator-pane">
      {!editing && (
        <label className="fld">
          <span className="fld-l">{t("Name")}</span>
          <Input value={name} maxLength={64} autoFocus placeholder={t("announcements")}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && submit()} />
        </label>
      )}

      <div className="fld">
        <span className="fld-l">{t("Who can use it")}</span>
        <div className="kind-grid">
          {KINDS.map((k) => (
            <button key={k.id} type="button"
              className={cx("kind-opt", kind === k.id && "is-active")}
              aria-pressed={kind === k.id}
              onClick={() => setKind(k.id)}>
              <Icon name={kindIcon(k.id)} size={14} />
              <span>{t(k.label)}</span>
            </button>
          ))}
        </div>
        <div className="fld-hint">{hint}</div>
      </div>

      {kind === "private" && (
        <div className="fld">
          <span className="fld-l">{t("Members")}</span>
          <div className="member-pick">
            {others.length === 0 && <div className="fld-hint">{t("Nobody else has joined yet.")}</div>}
            {others.map((m) => (
              <button key={m.id} type="button"
                className={cx("pick-opt", picked.has(m.id) && "is-active")}
                aria-pressed={picked.has(m.id)}
                onClick={() => toggle(m.id)}>
                <Icon name={picked.has(m.id) ? "check" : "user"} size={13} /> {m.username}
              </button>
            ))}
          </div>
          <div className="fld-hint">
            {t("You are always included, so you cannot lock yourself out of a channel you made. Admins can see private channels in order to moderate them.")}
          </div>
        </div>
      )}

      <div className="modal-actions">
        <Button variant="ghost" onClick={onClose} disabled={busy}>{t("Cancel")}</Button>
        <Button icon="check" onClick={submit} disabled={busy || (!editing && !name.trim())}>
          {editing ? t("Save") : t("Create channel")}
        </Button>
      </div>
      </div>
    </Modal>
  );
}
/// Choose what a shared file grants, either to everyone who can reach it or to
/// one member. The server refuses anything the caller does not hold themselves,
/// so this is about not offering a switch that will be rejected.
export function FilePermissionsDialog({ server, file, onClose, onSubmit }) {
  const { t } = useT();
  const [scope, setScope] = useState("default"); // "default" | member id
  const [perms, setPerms] = useState({
    view: file.can_view !== false,
    download: file.can_download !== false,
    delete: false,
    share: false,
  });
  const [busy, setBusy] = useState(false);

  const others = useMemo(
    () => (server?.members || []).filter((m) => !m.is_me),
    [server],
  );

  // Mirror the server's normalisation (no download without view, no share
  // without download), cascading in the direction of the switch the user moved:
  // re-deriving every rule let the implications undo the user's click.
  function toggle(key) {
    setPerms((p) => {
      const next = { ...p, [key]: !p[key] };
      if (next[key]) {
        // Turning a right on grants what it depends on.
        if (key === "share") next.download = true;
        if (key === "share" || key === "download" || key === "delete") next.view = true;
      } else {
        // Turning one off revokes everything that depended on it.
        if (key === "view") { next.download = false; next.delete = false; next.share = false; }
        if (key === "download") next.share = false;
      }
      return next;
    });
  }

  async function submit() {
    setBusy(true);
    try {
      await onSubmit(scope === "default" ? null : scope, perms);
      onClose();
    } finally { setBusy(false); }
  }

  const RIGHTS = [
    ["view", t("See it"), t("It appears in their file list and in the conversation.")],
    ["download", t("Download it"), t("They can save a copy of the actual file.")],
    ["delete", t("Remove it"), t("They can take this share down.")],
    ["share", t("Share it on"), t("They can post it in other channels or DMs.")],
  ];

  return (
    <Modal open onClose={onClose} width={470} icon="key"
      title={t("Who can use {name}", { name: file.name })}
      sub={t("Applies to this share only — the same file elsewhere keeps its own settings.")}>
      <div className="creator-pane">
        <div className="fld">
          <span className="fld-l">{t("Applies to")}</span>
          <div className="member-pick">
            <button type="button"
              className={cx("pick-opt", scope === "default" && "is-active")}
              aria-pressed={scope === "default"}
              onClick={() => setScope("default")}>
              <Icon name="users" size={13} /> {t("Everyone here")}
            </button>
            {others.map((m) => (
              <button key={m.id} type="button"
                className={cx("pick-opt", scope === m.id && "is-active")}
                aria-pressed={scope === m.id}
                onClick={() => setScope(m.id)}>
                <Icon name="user" size={13} /> {m.username}
              </button>
            ))}
          </div>
        </div>

        <div className="fld">
          <span className="fld-l">{t("They can")}</span>
          <div className="perm-list">
            {RIGHTS.map(([key, label, hint]) => (
              <button key={key} type="button"
                className={cx("perm-opt", perms[key] && "is-active")}
                aria-pressed={!!perms[key]}
                onClick={() => toggle(key)}>
                <Icon name={perms[key] ? "check" : "x"} size={14} />
                <span className="perm-txt">
                  <span className="perm-l">{label}</span>
                  <span className="perm-h">{hint}</span>
                </span>
              </button>
            ))}
          </div>
          <div className="fld-hint">
            {t("You can only pass on what you hold yourself, and you always keep full control of a file you shared.")}
          </div>
        </div>

        <div className="modal-actions">
          <Button variant="ghost" onClick={onClose} disabled={busy}>{t("Cancel")}</Button>
          <Button icon="check" onClick={submit} disabled={busy}>{t("Save")}</Button>
        </div>
      </div>
    </Modal>
  );
}

/// Pick a channel or member to re-share a file into.
export function ShareFileDialog({ server, file, onClose, onSubmit }) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  // Somewhere it already is, is not a destination.
  const channels = (server?.channels || []).filter(
    (c) => c.can_post !== false && c.id !== file.location,
  );
  const members = (server?.members || []).filter((m) => !m.is_me);

  async function pick(dest) {
    setBusy(true);
    try { await onSubmit(dest); onClose(); } finally { setBusy(false); }
  }

  return (
    <Modal open onClose={onClose} width={430} icon="swap"
      title={t("Share {name}", { name: file.name })}
      sub={t("It is stored once, so this does not upload it again.")}>
      <div className="creator-pane">
        <div className="fld">
          <span className="fld-l">{t("Channels")}</span>
          <div className="member-pick">
            {channels.length === 0 && <div className="fld-hint">{t("Nowhere else to post it.")}</div>}
            {channels.map((c) => (
              <button key={c.id} type="button" className="pick-opt" disabled={busy}
                onClick={() => pick({ channel: c.id })}>
                <Icon name={kindIcon(c.kind)} size={13} /> {c.name}
              </button>
            ))}
          </div>
        </div>
        <div className="fld">
          <span className="fld-l">{t("Direct message")}</span>
          <div className="member-pick">
            {members.length === 0 && <div className="fld-hint">{t("Nobody else has joined yet.")}</div>}
            {members.map((m) => (
              <button key={m.id} type="button" className="pick-opt" disabled={busy}
                onClick={() => pick({ peer: m.id })}>
                <Icon name="user" size={13} /> {m.username}
              </button>
            ))}
          </div>
        </div>
        <div className="modal-actions">
          <Button variant="ghost" onClick={onClose} disabled={busy}>{t("Cancel")}</Button>
        </div>
      </div>
    </Modal>
  );
}
