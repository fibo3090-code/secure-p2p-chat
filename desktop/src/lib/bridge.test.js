// @vitest-environment jsdom
//
// The bridge's pure parts: the two rules the dev mock mirrors from Rust, the
// error sanitiser, and the adapters that turn backend payloads into the shapes
// the components render.
//
// The mock is tested as well as the helpers. A dev mock that is *more*
// permissive than the real bridge is worse than none: it makes the security
// paths invisible during browser-based UI work, so the only place they are ever
// exercised is a user's machine.

import { describe, it, expect, vi, beforeEach } from "vitest";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";
import {
  isOpenableUrl,
  executionRisk,
  openGate,
  RISKY_EXTENSIONS,
  INERT_EXTENSIONS,
  friendlyError,
  summaryToConv,
  chatToContact,
  fmtDay,
  fmtTime,
  fmtWhen,
  api,
} from "./bridge.js";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");

describe("isOpenableUrl", () => {
  it("allows http and https", () => {
    expect(isOpenableUrl("http://example.com")).toBe(true);
    expect(isOpenableUrl("https://example.com/a?b=c")).toBe(true);
    expect(isOpenableUrl("HTTPS://EXAMPLE.COM")).toBe(true);
    expect(isOpenableUrl("  https://example.com  ")).toBe(true);
  });

  it("refuses the schemes that execute or read local state", () => {
    // `javascript:` and `data:` handed to window.open run in the opener's
    // origin — a message body would be enough to script the app.
    for (const url of [
      "javascript:alert(1)",
      "JavaScript:alert(1)",
      "data:text/html,<script>alert(1)</script>",
      "file:///etc/passwd",
      "chat-p2p://invite/abc",
      "vbscript:msgbox(1)",
      "",
      null,
      undefined,
    ]) {
      expect(isOpenableUrl(url)).toBe(false);
    }
  });

  it("is not fooled by a scheme appearing later in the string", () => {
    expect(isOpenableUrl("javascript:void(https://example.com)")).toBe(false);
  });
});

describe("executionRisk", () => {
  it("catches the classic double extension — only the last one counts", () => {
    expect(executionRisk("holiday.jpg.exe")).toBe("exe");
    expect(executionRisk("invoice.pdf.js")).toBe("js");
  });

  it("covers Windows, Unix and cross-platform runtimes", () => {
    for (const [name, ext] of [
      ["setup.msi", "msi"], ["run.bat", "bat"], ["thing.lnk", "lnk"],
      ["script.ps1", "ps1"], ["app.desktop", "desktop"], ["tool.sh", "sh"],
      ["bundle.jar", "jar"], ["thing.appimage", "appimage"], ["pkg.deb", "deb"],
    ]) {
      expect(executionRisk(name)).toBe(ext);
    }
  });

  it("is case-insensitive", () => {
    expect(executionRisk("HOLIDAY.EXE")).toBe("exe");
  });

  it("passes ordinary content through", () => {
    for (const name of ["photo.png", "report.pdf", "notes.txt", "archive.zip", "README", ""]) {
      expect(executionRisk(name)).toBeNull();
    }
  });
});

describe("openGate", () => {
  it("opens known-inert content without asking", () => {
    for (const name of ["photo.PNG", "report.pdf", "notes.txt", "song.mp3", "clip.webm"]) {
      expect(openGate(name)).toBeNull();
    }
  });

  it("asks about anything else, saying whether it would run", () => {
    expect(openGate("setup.exe")).toEqual({ kind: "exe", runs: true });
    expect(openGate("page.html")).toEqual({ kind: "html", runs: true });
    expect(openGate("report.docx")).toEqual({ kind: "docx", runs: false });
    expect(openGate("README")).toEqual({ kind: "", runs: false });
  });

  // The mock's lists mirror the bridge's. A copy that drifts makes the mock
  // open something the app would hold back, and the dialog goes untested.
  it("mirrors both lists in commands/chats.rs exactly", () => {
    const rust = readFileSync(resolve(repo, "desktop/src-tauri/src/commands/chats.rs"), "utf8");
    const list = (name) => {
      const body = rust.match(new RegExp(`const ${name}: &\\[&str\\] = &\\[([\\s\\S]*?)\\];`))[1];
      return [...body.replace(/\/\/.*$/gm, "").matchAll(/"([^"]+)"/g)].map((m) => m[1]).sort();
    };
    expect([...RISKY_EXTENSIONS].sort()).toEqual(list("RISKY_EXTENSIONS"));
    expect([...INERT_EXTENSIONS].sort()).toEqual(list("INERT_EXTENSIONS"));
  });
});

describe("friendlyError", () => {
  it("keeps the sentence that says what failed", () => {
    expect(friendlyError("Connection refused")).toBe("Connection refused.");
    expect(friendlyError(new Error("invite fingerprint does not match its key")))
      .toBe("invite fingerprint does not match its key.");
  });

  it("strips absolute paths, which are the disclosure — not the explanation", () => {
    // A screenshot or a bug report should not carry the local username and
    // directory layout.
    expect(friendlyError("failed to open /home/maya/.local/share/P2PEM/history.json.enc"))
      .not.toMatch(/maya/);
    expect(friendlyError("failed to open C:\\Users\\Maya\\AppData\\P2PEM\\identity.json"))
      .not.toMatch(/Maya/);
    expect(friendlyError("could not read /Users/maya/Documents/x")).not.toMatch(/maya/);
  });

  it("drops the Error: prefix and source locations", () => {
    expect(friendlyError("Error: send failed")).toBe("send failed.");
    expect(friendlyError("TypeError: bad thing")).toBe("bad thing.");
    expect(friendlyError("send failed (session.rs:412:9)")).toBe("send failed.");
  });

  it("keeps the first cause of an anyhow chain rather than the whole wall", () => {
    expect(friendlyError("Failed to send message: Broken pipe: os error 32"))
      .toBe("Failed to send message.");
  });

  it("falls back rather than showing an empty toast", () => {
    expect(friendlyError("")).toBe("Something went wrong.");
    expect(friendlyError(null)).toBe("Something went wrong.");
    expect(friendlyError("/home/maya/x")).toBe("Something went wrong.");
    expect(friendlyError("", "Could not connect.")).toBe("Could not connect.");
  });

  it("never returns something with a double full stop", () => {
    expect(friendlyError("already ends in a period.")).toBe("already ends in a period.");
  });
});

describe("the dev mock", () => {
  // Outside Tauri, `api` is the mock. These assert the mock enforces the same
  // rules the Rust commands do.
  it("refuses a non-http(s) url exactly as the bridge does", async () => {
    await expect(api.openUrl("javascript:alert(1)")).rejects.toThrow(/http\(s\)/);
  });

  it("opens an http url", async () => {
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    await api.openUrl("https://example.com");
    expect(open).toHaveBeenCalledWith("https://example.com", "_blank", "noopener");
    open.mockRestore();
  });

  it("blocks opening a peer-sent executable until it is confirmed", async () => {
    const [chat] = await api.listConversations();
    const detail = await api.getConversation(chat.id);
    const risky = detail.messages.find((m) => m.content?.filename?.endsWith(".exe"));
    // The mock seeds one deliberately, so the confirmation dialog is reachable
    // in a plain browser.
    expect(risky).toBeTruthy();
    expect(risky.from_me).toBe(false);

    const blocked = await api.openFile(chat.id, risky.id, false, false);
    expect(blocked).toEqual({ opened: false, blocked: "exe", runs: true, filename: "holiday.jpg.exe" });

    const confirmed = await api.openFile(chat.id, risky.id, false, true);
    expect(confirmed.opened).toBe(true);
  });

  it("never gates revealing, and never gates ordinary content", async () => {
    const [chat] = await api.listConversations();
    const detail = await api.getConversation(chat.id);
    const risky = detail.messages.find((m) => m.content?.filename?.endsWith(".exe"));
    const ordinary = detail.messages.find((m) => m.content?.filename?.endsWith(".pdf"));

    expect((await api.openFile(chat.id, risky.id, true, false)).opened).toBe(true);
    expect((await api.openFile(chat.id, ordinary.id, false, false)).opened).toBe(true);
  });
});

describe("summaryToConv", () => {
  const base = { id: "c1", title: "Alice", last_at: null };

  it("only claims verified once a fingerprint was actually confirmed", () => {
    expect(summaryToConv({ ...base, verified: true }).trust).toBe("verified");
    expect(summaryToConv({ ...base, verified: false }).trust).toBe("unverified");
  });

  it("maps connection state to the three things the row can draw", () => {
    expect(summaryToConv({ ...base, connected: true }).state).toBe("connected");
    expect(summaryToConv({ ...base, placeholder: true }).state).toBe("hosting");
    expect(summaryToConv({ ...base }).state).toBe("offline");
  });

  it("normalises kind and transport whatever casing the backend sent", () => {
    const c = summaryToConv({ ...base, kind: "Group", transport: "Relay" });
    expect(c.kind).toBe("group");
    expect(c.transport).toBe("relay");
    expect(c.relay).toBe(true);
  });

  it("treats a community transport as relayed for the purposes of the badge", () => {
    expect(summaryToConv({ ...base, transport: "server" }).relay).toBe(true);
  });

  it("defaults an absent unread count to zero rather than NaN", () => {
    expect(summaryToConv(base).unread).toBe(0);
  });

  it("says something useful when there is no last message", () => {
    expect(summaryToConv({ ...base, connected: true }).last).toBe("Connected");
    expect(summaryToConv({ ...base, placeholder: true }).last).toBe("Waiting for a peer…");
    expect(summaryToConv(base).last).toBe("");
  });
});

describe("chatToContact", () => {
  const chat = {
    id: "c1", title: "Alice", peer_fingerprint: "ab".repeat(32), is_host_placeholder: false,
    kind: "dm", transport: "direct", messages: [],
  };

  it("returns null for no chat rather than throwing", () => {
    expect(chatToContact(null)).toBeNull();
  });

  it("treats a stored peer fingerprint as completed verification", () => {
    expect(chatToContact(chat, true).trust).toBe("verified");
    expect(chatToContact({ ...chat, peer_fingerprint: null }, true).trust).toBe("unverified");
  });

  it("adapts a text message", () => {
    const [m] = chatToContact({
      ...chat,
      messages: [{ id: "m1", from_me: true, delivered: true, timestamp: 0, content: { type: "text", text: "hi" } }],
    }, true).messages;
    expect(m).toMatchObject({ id: "m1", from: "me", text: "hi", delivered: true });
  });

  it("gates a file card's actions on whether its path was ever recorded", () => {
    const withPath = chatToContact({
      ...chat,
      messages: [{ id: "f1", from_me: false, timestamp: 0, content: { type: "file", filename: "a.png", size: 2048, path: "/dl/a.png" } }],
    }, true).messages[0];
    expect(withPath).toMatchObject({ kind: "file", name: "a.png", hasPath: true, size: "2.0 KB" });

    // Old history has no path; the card must render as plain rather than
    // offering an open that cannot work.
    const without = chatToContact({
      ...chat,
      messages: [{ id: "f2", from_me: false, timestamp: 0, content: { type: "file", filename: "a.png", size: 2048 } }],
    }, true).messages[0];
    expect(without.hasPath).toBe(false);
  });

  it("uses the placeholder flag for the hosting state", () => {
    expect(chatToContact({ ...chat, is_host_placeholder: true }, false).state).toBe("hosting");
    expect(chatToContact(chat, false).state).toBe("offline");
    expect(chatToContact(chat, true).state).toBe("connected");
  });

  // A dial in flight (or one that just failed) is not "Connected".
  it("reads a session that is not past verification as connecting", () => {
    expect(chatToContact(chat, true, false).state).toBe("connecting");
    expect(chatToContact(chat, true, true).state).toBe("connected");
    expect(summaryToConv({ id: "x", title: "X", connected: true, ready: false }).state).toBe("connecting");
    expect(summaryToConv({ id: "x", title: "X", connected: true, ready: false, placeholder: true }).state).toBe("connected");
  });
});

describe("fmtTime", () => {
  it("renders a wall-clock time", () => {
    // Locale-dependent, so assert the shape rather than a literal.
    expect(fmtTime("2026-08-20T13:45:00Z")).toMatch(/\d{1,2}[:.]\d{2}/);
  });

  it("returns empty rather than 'Invalid Date' for junk", () => {
    // These land in message rows; "Invalid Date" beside a message reads as data
    // loss to the user, where an empty stamp reads as "no timestamp".
    expect(fmtTime("not a date")).toBe("");
    expect(fmtTime(null)).toBe("");
    expect(fmtTime(undefined)).toBe("");
  });
});

describe("fmtWhen", () => {
  it("gives a time for today and a weekday within the week", () => {
    const now = new Date();
    expect(fmtWhen(now.toISOString())).toMatch(/\d{1,2}[:.]\d{2}/);

    const threeDaysAgo = new Date(now.getTime() - 3 * 86400000);
    expect(fmtWhen(threeDaysAgo.toISOString())).toMatch(/[A-Za-z]{3}/);
  });

  it("falls back to a short date beyond a week", () => {
    const longAgo = new Date(Date.now() - 60 * 86400000);
    const out = fmtWhen(longAgo.toISOString());
    expect(out).toBeTruthy();
    expect(out).not.toMatch(/^\d{1,2}[:.]\d{2}$/);
  });

  it("is empty for a missing or unparseable stamp", () => {
    expect(fmtWhen(null)).toBe("");
    expect(fmtWhen("")).toBe("");
    expect(fmtWhen("not a date")).toBe("");
  });
});

// Building an Intl formatter costs far more than using one, and the list calls
// this once per conversation on every render: with 1,000 conversations that was
// most of a 55 ms keystroke.
describe("date formatters", () => {
  it("are built once per shape, not once per call", () => {
    const now = Date.now();
    const stamps = [0, 3, 200].map((days) => new Date(now - days * 86400000).toISOString());
    const all = () => stamps.forEach((s) => { fmtWhen(s); fmtTime(s); fmtDay(s); });
    all();
    const built = vi.spyOn(Intl, "DateTimeFormat");
    const localised = vi.spyOn(Date.prototype, "toLocaleDateString");
    for (let i = 0; i < 50; i++) all();
    const calls = [built.mock.calls.length, localised.mock.calls.length];
    built.mockRestore();
    localised.mockRestore();
    expect(calls).toEqual([0, 0]);
  });
});

describe("fmtDay", () => {
  it("names today and yesterday rather than printing a date", () => {
    expect(fmtDay(Date.now())).toBe("Today");
    expect(fmtDay(Date.now() - 86400000)).toBe("Yesterday");
  });

  it("returns nothing for an unparseable timestamp", () => {
    expect(fmtDay("not a date")).toBe("");
  });
});

describe("queued messages", () => {
  const chat = (messages) => ({ id: "c", title: "Alice", peer_fingerprint: "aa", messages });
  const text = (over) => ({ id: "m", from_me: true, timestamp: 0, content: { type: "text", text: "hi" }, ...over });

  it("is waiting for the key it was written to, held for any other, and nothing once sent", () => {
    const c = chatToContact(chat([
      text({ id: "w", queued_for: "aa" }),
      text({ id: "h", queued_for: "bb" }),
      text({ id: "s" }),
      text({ id: "p", from_me: false, queued_for: "aa" }),
    ]), false);
    expect(c.messages.map((m) => m.queued)).toEqual(["waiting", "held", null, null]);
  });
});
