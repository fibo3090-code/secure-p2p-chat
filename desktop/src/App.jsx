import { useCallback, useEffect, useRef, useState } from "react";
import { api, onBridge, summaryToConv, chatToContact, friendlyError, normalizeTransport } from "./lib/bridge.js";
import { localizeBackend } from "./lib/backendText.js";
import { computeUnread } from "./lib/partyUnread.js";
import { Icon } from "./lib/Icon.jsx";
import { Logo } from "./components/Logo.jsx";
import { cx, Avatar } from "./components/ui.jsx";
import { ConvList, ChatPane } from "./components/Messages.jsx";
import { Reachability } from "./components/Reachability.jsx";
import { BootScreen, LockScreen, SetPasswordScreen, BackupPrompt } from "./components/Onboarding.jsx";
import { Creator } from "./components/Creator.jsx";
import { Verify } from "./components/Verify.jsx";
import { Contacts } from "./components/Contacts.jsx";
import { Settings } from "./components/Settings.jsx";
import { Parties } from "./components/Parties.jsx";
import { Relays } from "./components/Relays.jsx";
import { Toasts } from "./components/Toasts.jsx";
import { HistoryBanner } from "./components/HistoryBanner.jsx";
import { RenameDialog, ConfirmDelete, ConfirmBlock, InfoDialog } from "./components/ChatDialogs.jsx";
import { toast } from "./lib/toast.js";
import { t as tNow } from "./i18n/index.js";
import { loadTheme, saveTheme, themeScheme } from "./lib/themes.js";
import { loadTextSize, saveTextSize, applyTextSize } from "./lib/textSize.js";
import { I18nProvider, useT } from "./i18n/I18n.jsx";
import { t as tr } from "./i18n/index.js";

function RailBtn({ icon, label, active, onClick, badge }) {
  const { tn } = useT();
  // The badge is a bare number next to an icon, so a reader announced "Chats"
  // whether or not anything was waiting. Fold the count into the accessible
  // name and hide the visual duplicate.
  const unreadLabel = badge > 0 ? tn(badge, ", {n} unread", ", {n} unread") : "";
  return (
    <button className={cx("rail-btn", active && "is-active")} onClick={onClick} title={label}
      aria-label={`${label}${unreadLabel}`} aria-current={active ? "page" : undefined}>
      <Icon name={icon} size={20} />
      {/* A translated label can outgrow the 76px button ("Communautés"):
          tighten it rather than cut it to an ellipsis. */}
      <span className={cx("rail-label", label.length > 10 && "is-long")}>{label}</span>
      {badge > 0 && <span className="rail-badge" aria-hidden="true">{badge}</span>}
    </button>
  );
}

// Backoff for the startup `auth_status` handshake: quick first retries so a
// slow bridge is invisible, then back off so a hard failure doesn't spin.
const BOOT_RETRY_MS = [400, 800, 1600, 3200, 6400, 10000];

export default function App() {
  return (
    <I18nProvider>
      <AppShell />
    </I18nProvider>
  );
}

function AppShell() {
  const { t } = useT();
  const [auth, setAuth] = useState(null);
  // Boot state. `auth === null` used to render nothing at all, so a single
  // failed or slow `auth_status` left a permanently blank window with no
  // message, no spinner and no recovery. Now the failure is visible and retried.
  const [bootError, setBootError] = useState("");
  const [bootAttempt, setBootAttempt] = useState(0);
  // Shown once, right after a new identity is created.
  const [backupPrompt, setBackupPrompt] = useState(false);
  const [theme, setThemeState] = useState(loadTheme());
  const [nav, setNavState] = useState("chats");
  const setNav = useCallback((n) => { navRef.current = n; setNavState(n); }, []);
  const [convs, setConvs] = useState([]);
  const [activeId, setActiveId] = useState(null);
  const [active, setActive] = useState(null);
  const [query, setQuery] = useState("");
  const [draft, setDraft] = useState("");
  const [creatorOpen, setCreatorOpen] = useState(false);
  // Which tab the connection dialog opens on, so the get-started suggestions
  // land the user on the path they picked instead of a generic dialog.
  const [creatorMode, setCreatorMode] = useState("connect");
  const [creatorRelay, setCreatorRelay] = useState(false);
  const [fpReq, setFpReq] = useState(null);
  const [renameTarget, setRenameTarget] = useState(null);
  const [deleteTarget, setDeleteTarget] = useState(null);
  const [blockTarget, setBlockTarget] = useState(null);
  const [infoTarget, setInfoTarget] = useState(null);
  // Unread is computed by the bridge from a read mark persisted inside the
  // encrypted history, so a message that arrived while the app was closed is
  // still unread on the next launch. The refs mirror the open conversation and
  // visibility so the event-driven refresh never reads a stale closure.
  const activeIdRef = useRef(null);
  // Conversations past verification at the last refresh (null before the
  // first), the dialog's state and `openConv`, for the refresh that runs from
  // a bridge event and must not read stale closures.
  const readyRef = useRef(null);
  const creatorOpenRef = useRef(false);
  const openConvRef = useRef(null);
  // How many messages of the open conversation are asked for. Grows when the
  // user goes back through it, and returns to the bridge's default on a switch.
  const limitRef = useRef(undefined);
  const convsRef = useRef(convs);
  convsRef.current = convs;
  const visibleRef = useRef(true);
  // The open conversation is only "on screen" while the Chats section is: a
  // conversation left open behind Communities or Settings had its arrivals
  // marked read (no badge, no notification) though nobody could see them.
  const navRef = useRef("chats");
  const [transfers, setTransfers] = useState([]);
  // Saved contacts, so an offline conversation can offer "Reconnect" — the
  // notice used to say "reconnect to this peer" with nothing on screen that did.
  const [savedContacts, setSavedContacts] = useState([]);
  const [partyUnread, setPartyUnread] = useState(0);
  // Conversation lock: when on, no new peer can connect (listener stopped,
  // auto-rehost paused). Existing sessions keep running.
  const [locked, setLockedState] = useState(false);
  // Does the user actually have the window in front of them? Pushed down to the
  // bridge so "notify when a message arrives in the background" means it.
  // `visible` is tracked separately because it is the far more reliable of the
  // two signals — see the effect below.
  const [focused, setFocused] = useState(true);
  const [visible, setVisible] = useState(true);

  const setTheme = useCallback((id) => { setThemeState(id); saveTheme(id); }, []);
  const [textSize, setTextSizeState] = useState(loadTextSize());
  const setTextSize = useCallback((id) => { setTextSizeState(id); saveTextSize(id); }, []);
  useEffect(() => { applyTextSize(textSize); }, [textSize]);
  const openCreator = useCallback((mode = "connect", relay = false) => {
    setCreatorMode(mode);
    setCreatorRelay(relay);
    setCreatorOpen(true);
  }, []);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    document.documentElement.setAttribute("data-scheme", themeScheme(theme));
    document.documentElement.setAttribute("data-density", "regular");
  }, [theme]);

  const refreshAuth = useCallback(async () => {
    const status = await api.authStatus();
    setAuth(status);
    setBootError("");
    return status;
  }, []);

  // Keep trying until the bridge answers. Every failure is shown, so the user
  // knows the app is working on it rather than staring at an empty window.
  useEffect(() => {
    if (auth) return undefined;
    let cancelled = false;
    let timer;
    (async () => {
      try {
        await refreshAuth();
      } catch (e) {
        if (cancelled) return;
        setBootError(String(e?.message || e) || tr("The backend did not respond."));
        const delay = BOOT_RETRY_MS[Math.min(bootAttempt, BOOT_RETRY_MS.length - 1)];
        timer = setTimeout(() => !cancelled && setBootAttempt((n) => n + 1), delay);
      }
    })();
    return () => { cancelled = true; clearTimeout(timer); };
  }, [auth, bootAttempt, refreshAuth]);

  // Window focus + visibility, tracked separately because they are trusted
  // differently:
  //
  // - `visible` (visibilityState) is reliable across webviews and is what gates
  //   clearing unread. If it were gated on focus instead, a webview that
  //   under-reports `hasFocus()` would leave conversations badged forever —
  //   a worse failure than an occasional extra notification.
  // - `focused` (visible AND hasFocus) is what the notification gate uses:
  //   suppressing a popup needs *more* confidence that the user is looking.
  useEffect(() => {
    const update = () => {
      const vis = document.visibilityState === "visible";
      const foc = vis && document.hasFocus();
      visibleRef.current = vis;
      setVisible(vis);
      setFocused(foc);
    };
    update();
    window.addEventListener("focus", update);
    window.addEventListener("blur", update);
    document.addEventListener("visibilitychange", update);
    return () => {
      window.removeEventListener("focus", update);
      window.removeEventListener("blur", update);
      document.removeEventListener("visibilitychange", update);
    };
  }, []);

  const ready = auth?.state === "ready";

  // The history cannot be read, or can no longer be written: the banner stays
  // up until it is resolved. Asked at unlock, and again whenever the bridge
  // says that saving started or stopped failing, or held back a close.
  const [historyIssue, setHistoryIssue] = useState(null);
  useEffect(() => {
    if (!ready) return undefined;
    let live = true;
    const check = () => {
      api.historyStatus()
        .then((s) => { if (live) setHistoryIssue(s && (s.error || s.save_error) ? s : null); })
        .catch(() => {});
    };
    const un = onBridge("history-status", check);
    check();
    return () => { live = false; un.then((f) => f()); };
  }, [ready]);

  // Tell the bridge what is on screen. ChatManager owns no window handle, so
  // without this it cannot tell a background message from one the user is
  // reading right now.
  useEffect(() => {
    if (!ready) return;
    api.setPresence(focused, nav === "chats" ? activeId : null).catch(() => {});
  }, [ready, focused, activeId, nav]);

  // Fetch a conversation and put it on screen, unless the user has moved on.
  const loadActive = useCallback(async (id, list) => {
    const limit = limitRef.current;
    const chat = await api.getConversation(id, limit);
    // The user may have switched while this was in flight; showing it now would
    // put A on screen with B as the recipient. The same goes for an answer that
    // holds fewer messages than have been asked for since.
    if (activeIdRef.current !== id || limitRef.current !== limit) return;
    const row = list.find((c) => c.id === id);
    setActive(chatToContact(chat, row?.connected, row?.ready, row?.awaiting_peer, row?.name_from_peer, row?.reconnecting));
  }, []);

  const refresh = useCallback(async () => {
    if (!ready) return;
    try {
      const list = await api.listConversations();
      // `unread` comes from the bridge (a persisted read mark), so it is already
      // correct across restarts. The only local adjustment is optimistic: the
      // conversation the user is looking at right now reads as zero immediately,
      // instead of flashing a badge until `mark_read` round-trips.
      const cur = activeIdRef.current;
      // A conversation that just became ready (its safety code accepted
      // here — the peer may still be checking ours, which ChatPane says —
      // or a known peer reconnecting through a relay) is opened when
      // nothing else is: after accepting the code the user was left on
      // "Select a conversation", and a relay session that connected changed
      // nothing on screen at all, the dialog still showing the token.
      const nowReady = new Set(list.filter((c) => c.ready && !c.placeholder).map((c) => c.id));
      const before = readyRef.current;
      readyRef.current = nowReady;
      if (before) {
        const arrivals = list.filter((c) => nowReady.has(c.id) && !before.has(c.id));
        const first = arrivals[0];
        const open = first && openConvRef.current &&
          (creatorOpenRef.current || (!activeIdRef.current && navRef.current === "chats"));
        if (open) {
          setCreatorOpen(false);
          openConvRef.current(first.id);
        }
        // Anyone who connected somewhere the user is not looking — a relay
        // session joined from the Relays page said nothing at all.
        for (const c of arrivals) {
          const onScreen = (open && c.id === first.id) ||
            (c.id === activeIdRef.current && navRef.current === "chats");
          // Module-level `t`: this callback is built once, the language can change.
          if (!onScreen) toast(tNow("Connected to {address}", { address: c.title }), "success");
        }
      }
      setConvs(list.map((c) => (
        c.id === cur && visibleRef.current && navRef.current === "chats" ? { ...c, unread: 0 } : c
      )));
      // Live file-transfer progress, shown in the chat pane.
      api.listTransfers().then(setTransfers).catch(() => {});
      // The pending TOFU prompt is authoritative state on the bridge, which
      // holds a queue: adopt whichever is at the head (so a second peer's
      // prompt is surfaced once the first is answered, instead of being lost),
      // and drop ours when there is none left — a prompt whose session already
      // died can never be answered, and an undismissable dialog for it would
      // wedge the app.
      api.pendingFingerprint()
        .then((p) => setFpReq((cur) => (p && cur && cur.chat_id === p.chat_id ? cur : p)))
        .catch(() => {});
      api.lockState().then(setLockedState).catch(() => {});
      api.listContacts().then((l) => setSavedContacts(l || [])).catch(() => {});
      setActiveId((cur) => {
        if (cur) {
          loadActive(cur, list).catch(() => {});
        }
        return cur;
      });
    } catch { /* ignore */ }
  }, [ready, loadActive]);

  useEffect(() => {
    if (!ready) return;
    refresh();
    const u1 = onBridge("state-updated", () => refresh());
    // Only transfer progress moved: refetch the transfer list, not every
    // conversation (PERF-01).
    const u5 = onBridge("transfers-updated", () => {
      api.listTransfers().then(setTransfers).catch(() => {});
    });
    // Someone is connecting: the safety-code prompt is what matters now, so it
    // must not open stacked under the New connection dialog (Escape closed the
    // wrong one).
    const u2 = onBridge("fingerprint-request", (e) => { setCreatorOpen(false); setFpReq(e.payload); });
    const u3 = onBridge("toast", (e) => {
      const text = localizeBackend(e.payload.message);
      if (text) toast(text, e.payload.level);
    });
    // Communities unread total for the rail badge — computed here (not in the
    // Parties pane) so messages arriving while another tab is open still badge.
    const u4 = onBridge("party-updated", async () => {
      try { setPartyUnread(computeUnread(await api.partyList()).total); } catch { /* ignore */ }
    });
    return () => { [u1, u2, u3, u4, u5].forEach((u) => u.then((f) => f())); };
  }, [ready, refresh]);

  // Stable: every row of the conversation list is memoised on it.
  const openConv = useCallback(async (id) => {
    setActiveId(id);
    activeIdRef.current = id;
    limitRef.current = undefined;
    // Opening a conversation reads it. Clear the badge locally for an instant
    // response; `mark_read` persists it so the badge stays cleared next launch.
    setConvs((cs) => cs.map((c) => (c.id === id ? { ...c, unread: 0 } : c)));
    api.markRead(id).catch(() => {});
    setNav("chats");
    // Drafts are per-conversation: clear on switch so unsent text can't follow
    // the user into another thread and be sent to the wrong recipient.
    setDraft("");
    try { await loadActive(id, convsRef.current); } catch { /* ignore */ }
  }, [loadActive, setNav]);

  // The user went back past what the bridge sent. Ask for double what is
  // needed, so a long read back costs few round trips.
  const loadEarlier = useCallback((needed) => {
    const id = activeIdRef.current;
    if (!id) return;
    limitRef.current = needed * 2;
    loadActive(id, convsRef.current).catch((e) => toast(friendlyError(e), "error"));
  }, [loadActive]);

  // A message still waiting on this device: send it now (a held one — the
  // peer's key changed after it was written — goes only this way), or delete
  // it. Stable identities, because they are props `MessageItem` memoises on.
  const activeConvId = active ? active.id : null;
  const sendQueued = useCallback(async (m) => {
    if (!activeConvId) return;
    try { await api.sendQueued(activeConvId, m.id); }
    catch (e) { toast(friendlyError(e), "error"); return; }
    refresh();
  }, [activeConvId, refresh]);
  const discardQueued = useCallback(async (m) => {
    if (!activeConvId) return;
    try { await api.discardQueued(activeConvId, m.id); }
    catch (e) { toast(friendlyError(e), "error"); return; }
    refresh();
  }, [activeConvId, refresh]);

  // Clear the read mark for the conversation the user is actually looking at.
  // Keyed on that conversation's message count so an arrival in the open chat
  // is marked read too, without firing on every idle poll.
  const activeMessages = convs.find((c) => c.id === activeId)?.messages ?? 0;
  useEffect(() => {
    if (!ready || !activeId || !visible || nav !== "chats") return;
    api.markRead(activeId).catch(() => {});
  }, [ready, activeId, visible, activeMessages, nav]);

  if (!auth) {
    return (
      <BootScreen error={bootError} retrying={!bootError}
        onRetry={() => { setBootError(""); setBootAttempt((n) => n + 1); }} />
    );
  }

  // Startup found an identity file it could not read. The backend refuses to
  // replace it (that would abandon the user's history and their contacts'
  // trust), so there is nothing to retry — explain and stop.
  if (auth.state === "error") {
    return <BootScreen fatal error={auth.error || t("The identity could not be loaded.")} />;
  }

  if (auth.state === "unlock") {
    return <LockScreen onUnlock={async (pw) => {
      try { await api.unlock(pw); await refreshAuth(); return ""; } catch (e) { return friendlyError(e); }
    }} />;
  }
  if (auth.state === "set_password") {
    return <SetPasswordScreen minLength={auth.min_password_len}
      onSet={async (pw, name) => {
        try {
          await api.setPassword(pw);
          // The name goes into invite links; without asking, everyone was "User".
          if (name) { try { await api.setDisplayName(name); } catch { /* can be set in Settings */ } }
          await refreshAuth();
          // A brand-new identity is exactly when a backup matters and exactly
          // when nobody thinks to make one — so ask here, once, with the action
          // attached rather than only a warning that it can't be reset.
          setBackupPrompt(true);
          return "";
        } catch (e) { return friendlyError(e); }
      }} />;
  }
  if (backupPrompt) {
    return <BackupPrompt onSkip={() => setBackupPrompt(false)}
      onExport={() => api.exportIdentity()} />;
  }

  const contacts = convs.map(summaryToConv);
  // Listeners are a state of the app, not people: they live in the
  // reachability status, not among the conversations.
  const listRows = contacts.filter((c) => !c.placeholder);
  const listeners = contacts.filter((c) => c.placeholder);
  // People, not listeners: a host's listener holds a live session too, and
  // counting it made a host with one peer read "2 connected".
  const connCount = listRows.filter((c) => c.state === "connected").length;

  creatorOpenRef.current = creatorOpen;
  openConvRef.current = openConv;

  async function send() {
    const text = draft.trim();
    // Send to the conversation that is on screen, and only when it is the
    // selected one. They can differ for a moment while a switch is loading;
    // sending to `activeId` then delivered the text to a conversation other
    // than the one the user was looking at (audit UI-02).
    const target = active && active.id === activeId ? active.id : null;
    if (!text || !target) return;
    setDraft("");
    // Restore the draft if the send fails, so a transient error doesn't lose
    // what the user typed — but only into the conversation it was meant for.
    try { await api.sendMessage(target, text); }
    catch (e) {
      if (activeIdRef.current === target) setDraft(text);
      toast(friendlyError(e), "error");
      return;
    }
    refresh();
  }

  // The saved contact behind a conversation: the bridge's own association
  // first, then a matching verified fingerprint.
  function savedContactFor(c) {
    if (!c) return null;
    return savedContacts.find((k) => k.chat_id === c.id)
      || (c.fingerprint ? savedContacts.find((k) => k.fingerprint === c.fingerprint) : null)
      || null;
  }

  // What Reconnect dials: the saved contact, or else the address the user
  // dialled to start this conversation — without it a conversation begun by
  // typing an address could only offer "Copy invite link" once it went quiet.
  function contactFor(c) {
    const saved = savedContactFor(c);
    if (saved) return saved;
    const dialAddress = c && convs.find((s) => s.id === c.id)?.dial_address;
    return dialAddress
      ? { address: dialAddress, reachable: true, trust: c.trust, fromDial: true }
      : null;
  }

  // Throws on failure: the offline strip shows what went wrong and what the
  // other person needs to do, instead of a toast that disappears.
  async function reconnect(c) {
    const k = contactFor(c);
    if (!k) return;
    if (k.fromDial) await api.redial(c.id);
    else await api.connectContact(k.id);
    refresh();
  }

  async function sendFile(c) {
    try { await api.sendFile(c.id); refresh(); }
    catch (e) { toast(friendlyError(e), "error"); }
  }

  async function doRename(id, title) {
    setRenameTarget(null);
    try { await api.renameChat(id, title); toast(t("Conversation renamed"), "success"); refresh(); }
    catch (e) { toast(friendlyError(e), "error"); }
  }

  // "Stop listening" stops the listener. It used to delete the listener's
  // placeholder conversation, which the backend read as "listener consumed"
  // and reopened within a second.
  async function stopListening(id) {
    try {
      // A relay rendezvous can run beside the direct listener; stopping it
      // must leave the other one alone (`delete_chat` on a listener stops
      // only that listener).
      const listener = convs.find((c) => c.id === id);
      if (listener && listener.placeholder && normalizeTransport(listener.transport) === "relay") await api.deleteChat(id);
      else await api.stopHost();
      if (activeId === id) { setActiveId(null); activeIdRef.current = null; setActive(null); }
      toast(t("Stopped listening"), "info");
      refresh();
    } catch (e) { toast(friendlyError(e), "error"); }
  }

  async function disconnectChat(c) {
    try { await api.disconnect(c.id); toast(t("Disconnected from {name}", { name: c.name }), "info"); refresh(); }
    catch (e) { toast(friendlyError(e), "error"); }
  }

  async function saveContact(c) {
    try { await api.saveContact(c.id); toast(t("{name} saved to your contacts", { name: c.name }), "success"); refresh(); }
    catch (e) { toast(friendlyError(e), "error"); }
  }

  async function unblockChat(c) {
    const k = savedContactFor(c);
    if (!k) return;
    try { await api.unblockContact(k.id); refresh(); }
    catch (e) { toast(friendlyError(e), "error"); }
  }

  async function blockChat(c) {
    setBlockTarget(null);
    // The bridge announces it ("Blocked …"); saying it here too stacked two.
    try { await api.blockChat(c.id); refresh(); }
    catch (e) { toast(friendlyError(e), "error"); }
  }

  async function doDelete(id) {
    setDeleteTarget(null);
    if (contacts.find((c) => c.id === id)?.placeholder) { await stopListening(id); return; }
    try {
      await api.deleteChat(id);
      if (activeId === id) { setActiveId(null); activeIdRef.current = null; setActive(null); }
      toast(t("Conversation deleted"), "success");
      refresh();
    } catch (e) { toast(friendlyError(e), "error"); }
  }

  return (
    <div className="app-root">
      {/* Skip links, first in the tab order. The window opens focused on the
          titlebar, so a keyboard user reaching the message box crossed the lock
          button, "New connection", the theme menu, five rail buttons and every
          conversation in the list — twenty-plus stops before typing, every
          launch. Hidden until focused (see .skip-link). */}
      <a className="skip-link" href="#main-content">{t("Skip to main content")}</a>
      {nav === "chats" && activeId && (
        <a className="skip-link" href="#composer-input">{t("Skip to message box")}</a>
      )}
      {historyIssue && (
        <HistoryBanner issue={historyIssue} onSetAside={async () => {
          const moved = await api.setAsideHistory();
          setHistoryIssue(null);
          toast(moved ? t("Old history kept as {file}", { file: moved }) : t("Started a new history"), "info");
        }} />
      )}
      <div className="app-body">
        {/* role + label are explicit: <nav> carries the landmark implicitly, but
            an unlabelled one is announced only as "navigation", and this app has
            more than one region a reader will call that. Naming it is what makes
            the landmark list usable. */}
        <nav className="rail" role="navigation" aria-label={t("Primary")}>
          {/* The app's one brand moment inside the shell. There is no app-wide
              title bar any more: the window already has one, and ours only held
              controls that each had a better home (theme → Settings, new
              conversation → the list header, the peer gate → the rail foot). */}
          <div className="rail-brand" title="P2PEM">
            <Logo size={36} title="P2PEM" />
          </div>
          <div className="rail-nav">
            <RailBtn icon="message" label={t("Chats")} active={nav === "chats"} onClick={() => setNav("chats")}
              badge={convs.reduce((n, c) => n + (c.unread || 0), 0)} />
            <RailBtn icon="users" label={t("Communities")} active={nav === "parties"} onClick={() => setNav("parties")}
              badge={partyUnread} />
            <RailBtn icon="server" label={t("Relays")} active={nav === "relays"} onClick={() => setNav("relays")} />
            <RailBtn icon="user" label={t("Contacts")} active={nav === "contacts"} onClick={() => setNav("contacts")} />
            <RailBtn icon="settings" label={t("Settings")} active={nav === "settings"} onClick={() => setNav("settings")} />
          </div>
          <div className="rail-foot">
            <button className="rail-id"
              title={t("{name} — open your identity settings", { name: auth.name })}
              aria-label={t("{name} — open your identity settings", { name: auth.name })}
              onClick={() => setNav("settings")}>
              <Avatar name={auth.name} size={34} />
            </button>
          </div>
        </nav>

        {nav === "chats" && (
          <>
            <aside className="col-list">
              <ConvList contacts={listRows} activeId={activeId} onSelect={openConv}
                onAdd={() => openCreator()} query={query} setQuery={setQuery}
                connectedCount={connCount} gateClosed={locked}
                status={
                  <Reachability listeners={listeners} locked={locked} connected={connCount}
                    onChanged={refresh}
                    onToggleLock={async () => {
                      try { await api.setLocked(!locked); setLockedState(!locked); toast(!locked ? t("Closed to new peers") : t("Accepting new peers"), "info"); }
                      catch (e) {
                        toast(friendlyError(e), "error");
                        // An unlock whose listener failed still unlocked:
                        // show the state the backend is in, not the one asked for.
                        api.lockState().then(setLockedState).catch(() => {});
                      }
                    }}
                    onStopListening={(l) => stopListening(l.id)} />
                } />
            </aside>
            <main className="col-main" id="main-content" tabIndex={-1}>
              <ChatPane contact={active && (() => {
                const row = contacts.find((c) => c.id === active.id);
                return row ? { ...active, isContact: row.isContact, blocked: row.blocked } : active;
              })()} draft={draft} setDraft={setDraft} onSend={send}
                onSendQueued={sendQueued} onDiscardQueued={discardQueued}
                onSendFile={sendFile} onLoadEarlier={loadEarlier}
                reconnectContact={contactFor(active)}
                onReconnect={reconnect}
                // A user with no conversations at all gets the get-started
                // panel rather than "select a conversation" with nothing to select.
                isFirstRun={listRows.length === 0}
                gateClosed={locked}
                waiting={(() => {
                  const unread = convs.filter((c) => (c.unread || 0) > 0);
                  return unread.length ? {
                    total: unread.reduce((n, c) => n + c.unread, 0), chats: unread.length,
                    firstId: unread[0].id, firstName: unread[0].title,
                  } : null;
                })()}
                onJump={(id) => id && openConv(id)}
                onStart={openCreator}
                // A swallowed failure here is a cancel button that does
                // nothing, on a transfer the user is actively trying to stop.
                onCancelTransfer={(id) =>
                  api.cancelTransfer(id).catch((e) => toast(t("Could not cancel: {error}", { error: friendlyError(e) }), "error"))}
                transfers={transfers.filter((t) =>
                  // done/cancelled rows can linger in the snapshot until the next
                  // transfer; the completed file already shows as a message, so
                  // only surface in-flight work and failures (with their reason).
                  t.chat_id === activeId && t.status !== "done" && t.status !== "cancelled")}
                onAcceptTransfer={async (t) => {
                  try { await api.acceptTransfer(t.id); refresh(); } catch (e) { toast(friendlyError(e), "error"); }
                }}
                onDeclineTransfer={async (t) => {
                  try { await api.declineTransfer(t.id); refresh(); } catch (e) { toast(friendlyError(e), "error"); }
                }}
                onVerify={async (c) => {
                  // Open the accept/reject dialog only when a real TOFU request
                  // is pending for this chat; an established chat has nothing to
                  // confirm, so show the read-only fingerprint instead.
                  try {
                    const p = await api.pendingFingerprint();
                    if (p && p.chat_id === c.id) { setFpReq(p); return; }
                  } catch { /* ignore */ }
                  setInfoTarget(c);
                }}
                onRename={(c) => setRenameTarget(c)}
                onDelete={(c) => setDeleteTarget(c)}
                onDisconnect={disconnectChat}
                onSaveContact={saveContact}
                onBlock={(c) => setBlockTarget(c)}
                onUnblock={unblockChat}
                onInfo={(c) => setInfoTarget(c)} />
            </main>
          </>
        )}
        {nav === "contacts" && (
          <main className="col-full" id="main-content" tabIndex={-1}><Contacts onConnected={() => { setNav("chats"); refresh(); }}
            onOpenChat={(id) => { if (convs.some((c) => c.id === id)) void openConv(id); }}
            connectedChats={new Set(convs.filter((c) => c.connected).map((c) => c.id))} /></main>
        )}
        {nav === "settings" && (
          <main className="col-full" id="main-content" tabIndex={-1}><Settings identity={auth} theme={theme} setTheme={setTheme} onIdentityChanged={refreshAuth}
            textSize={textSize} setTextSize={setTextSize} /></main>
        )}
        {nav === "parties" && <main className="col-full" id="main-content" tabIndex={-1}><Parties /></main>}
        {nav === "relays" && <main className="col-full" id="main-content" tabIndex={-1}><Relays onPair={(mode) => openCreator(mode, true)} /></main>}
      </div>

      <Creator open={creatorOpen} initialMode={creatorMode} initialRelay={creatorRelay} onClose={() => setCreatorOpen(false)} />
      <Verify req={fpReq} onClose={() => setFpReq(null)} />
      <RenameDialog target={renameTarget} onClose={() => setRenameTarget(null)} onSubmit={doRename} />
      <ConfirmDelete target={deleteTarget} onClose={() => setDeleteTarget(null)} onConfirm={doDelete} />
      <ConfirmBlock target={blockTarget} onClose={() => setBlockTarget(null)} onConfirm={blockChat} />
      <InfoDialog target={infoTarget} onClose={() => setInfoTarget(null)} myFingerprint={auth.fingerprint}
        onRename={(c) => setRenameTarget(c)} onDelete={(c) => setDeleteTarget(c)} />
      <Toasts />
    </div>
  );
}
