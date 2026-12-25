// @vitest-environment jsdom
//
// The conversation list and the chat pane — the two surfaces where a UI bug
// costs the user a message. Three rules are load-bearing enough to be pinned
// here: a composer with no session must refuse the keystroke rather than eat a
// paragraph — unless the peer is verified, when what is written waits on this
// device and says so, a second concurrent file send must be impossible, and opening a
// peer's executable must become a question rather than an execution.

import { describe, it, expect, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

// The components import `{ api }` from the bridge, so that one object is
// swapped for a stub. `real` keeps a handle on the genuine command set, which
// `stubApi` uses to reject a test that stubs a command that no longer exists.
const bridge = vi.hoisted(() => ({ api: {}, real: null }));
vi.mock("../lib/bridge.js", async (importOriginal) => {
  const actual = await importOriginal();
  bridge.real = actual.api;
  return { ...actual, api: bridge.api };
});

import { ConvList, ChatPane, rowStatusLabel } from "./Messages.jsx";
import { getDraft, setDraft } from "../lib/drafts.js";
import { stubApi, contactFixture, convFixture } from "../test/render.jsx";

function installApi(overrides) {
  const api = stubApi(bridge.real, overrides);
  Object.keys(bridge.api).forEach((k) => delete bridge.api[k]);
  Object.assign(bridge.api, api);
  return api;
}

beforeEach(() => {
  installApi({});
});

describe("rowStatusLabel", () => {
  it("puts the unread count first — it is what decides whether you open the row", () => {
    expect(rowStatusLabel(convFixture({ unread: 3 }))).toMatch(/^3 unread messages/);
    expect(rowStatusLabel(convFixture({ unread: 1 }))).toMatch(/^1 unread message,/);
    expect(rowStatusLabel(convFixture({ unread: 0 }))).not.toMatch(/unread/);
  });

  it("says out loud everything the row only draws as an icon", () => {
    const label = rowStatusLabel(
      convFixture({ trust: "unverified", transport: "relay", state: "offline", kind: "group" }),
    );
    expect(label).toContain("not verified");
    expect(label).toContain("over a relay");
    expect(label).toContain("offline");
    expect(label).toContain("group");
    expect(rowStatusLabel(convFixture({ trust: "verified", state: "connected" }))).toContain("verified");
  });

  it("does not call a listener unverified: there is nobody to verify yet", () => {
    // A warning that shows up where nothing is wrong is one people learn to skip.
    const label = rowStatusLabel(convFixture({ trust: "unverified", state: "hosting" }));
    expect(label).toContain("hosting");
    expect(label).not.toContain("verified");
  });
});

describe("ConvList", () => {
  const rows = [
    convFixture({ id: "a", name: "Alice", unread: 2 }),
    convFixture({ id: "b", name: "Bob", state: "offline", trust: "unverified" }),
  ];

  it("is a listbox of options, with the active row marked selected", () => {
    render(<ConvList contacts={rows} activeId="b" onSelect={() => {}} onAdd={() => {}} query="" setQuery={() => {}} />);
    const list = screen.getByRole("listbox", { name: "Conversations" });
    const options = within(list).getAllByRole("option");
    expect(options).toHaveLength(2);
    expect(options[1].getAttribute("aria-selected")).toBe("true");
    expect(options[0].getAttribute("aria-selected")).toBe("false");
  });

  it("moves between rows with the arrow keys, as a listbox promises", async () => {
    render(<ConvList contacts={rows} activeId="a" onSelect={() => {}} onAdd={() => {}} query="" setQuery={() => {}} />);
    const [alice, bob] = screen.getAllByRole("option");
    // One tab stop for the whole list: the selected row.
    expect(alice.tabIndex).toBe(0);
    expect(bob.tabIndex).toBe(-1);
    alice.focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(bob);
    await userEvent.keyboard("{Home}");
    expect(document.activeElement).toBe(alice);
  });

  it("announces the unread total in a live region", () => {
    render(<ConvList contacts={rows} activeId={null} onSelect={() => {}} onAdd={() => {}} query="" setQuery={() => {}} />);
    expect(screen.getByRole("status").textContent).toBe("2 unread messages");
  });

  it("names each row with its unread count and trust state", () => {
    render(<ConvList contacts={rows} activeId={null} onSelect={() => {}} onAdd={() => {}} query="" setQuery={() => {}} />);
    expect(screen.getByRole("option", { name: /Alice\. 2 unread messages/ })).toBeTruthy();
    expect(screen.getByRole("option", { name: /Bob\..*not verified/ })).toBeTruthy();
  });

  it("filters on the query and selects by id", async () => {
    const onSelect = vi.fn();
    render(<ConvList contacts={rows} activeId={null} onSelect={onSelect} onAdd={() => {}} query="ali" setQuery={() => {}} />);
    const options = screen.getAllByRole("option");
    expect(options).toHaveLength(1);
    await userEvent.click(options[0]);
    expect(onSelect).toHaveBeenCalledWith("a");
  });

  it("offers a way out when there is nothing to select", async () => {
    const onAdd = vi.fn();
    render(<ConvList contacts={[]} activeId={null} onSelect={() => {}} onAdd={onAdd} query="" setQuery={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: /Start a connection/ }));
    expect(onAdd).toHaveBeenCalled();
  });
});

describe("ChatPane composer", () => {
  const base = {
    draft: "",
    setDraft: () => {},
    onSend: () => {},
    transfers: [],
    onStart: () => {},
  };

  it("says what is known about a file that was sent, and no more", () => {
    const file = (id, extra) => ({ kind: "file", id, from: "me", name: `${id}.pdf`, size: "1.0 KB", progress: 100, t: "10:00", ts: "2026-01-01T10:00:00Z", ...extra });
    const { container } = render(<ChatPane {...base} contact={contactFixture({ state: "connected", trust: "verified", messages: [
      file("saved", { delivered: true }), file("held", { awaiting: true }), file("unknown", {}), file("cut", { failed: true }),
    ] })} />);
    expect([...container.querySelectorAll(".file-where")].map((e) => e.textContent))
      .toEqual(["Delivered", "Sent — not saved yet", "Sent — no confirmation", "Not sent"]);
  });

  it("says a lost connection is being dialled again, during and between attempts", () => {
    for (const state of ["offline", "connecting"]) {
      const { unmount } = render(<ChatPane {...base} contact={contactFixture({ state, trust: "verified", messages: [], reconnecting: true })} />);
      expect(screen.getByRole("status").textContent).toMatch(/Trying to get it back/);
      unmount();
    }
  });

  it("replaces the composer with an explanation when there is nobody to write to yet", () => {
    render(<ChatPane {...base} contact={contactFixture({ state: "offline", trust: "unverified", messages: [] })} />);
    // A send that cannot be delivered must never look like it worked: with no
    // verified peer the backend errors, so there is no message box at all.
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("status").textContent).toMatch(/is offline/);
    // With no saved contact behind it, there is nothing to redial — so no
    // Reconnect button that could only fail; the way out is the invite link.
    expect(screen.queryByRole("button", { name: /Reconnect/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Copy invite link/ })).toBeTruthy();
  });

  it("says why a reconnect failed and offers the invite link as the way out", async () => {
    const onReconnect = vi.fn(async () => { throw new Error("connection refused"); });
    render(<ChatPane {...base} contact={contactFixture({ state: "offline", messages: [] })}
      reconnectContact={{ id: "k1", reachable: true, trust: "verified", address: "10.0.0.5:12345" }} onReconnect={onReconnect} />);
    await userEvent.click(screen.getByRole("button", { name: /Reconnect/ }));
    expect(await screen.findByText(/Couldn't reach .* at 10\.0\.0\.5:12345/)).toBeTruthy();
    expect(screen.getByRole("button", { name: /Try again/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Copy invite link/ })).toBeTruthy();
  });

  it("offers Reconnect when the conversation has a reachable contact", async () => {
    const onReconnect = vi.fn();
    const contact = contactFixture({ state: "offline", messages: [] });
    render(<ChatPane {...base} contact={contact}
      reconnectContact={{ id: "k1", reachable: true, trust: "verified" }} onReconnect={onReconnect} />);
    await userEvent.click(screen.getByRole("button", { name: /Reconnect/ }));
    expect(onReconnect).toHaveBeenCalledWith(contact);
  });

  // Found on two real instances: a blocked peer's conversation still said
  // "what you write is sent when you reconnect", with the box open.
  it("says a blocked peer is blocked, offers Unblock, and holds nothing for them", async () => {
    const onUnblock = vi.fn();
    const contact = contactFixture({ state: "offline", blocked: true, messages: [] });
    render(<ChatPane {...base} contact={contact} onUnblock={onUnblock}
      reconnectContact={{ id: "k1", reachable: true, trust: "blocked" }} onReconnect={() => {}} />);
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("status").textContent).toMatch(/You blocked/);
    expect(screen.queryByText(/sent when you reconnect/)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /Unblock/ }));
    expect(onUnblock).toHaveBeenCalledWith(contact);
  });

  it("keeps the composer for an offline verified peer and says the message will wait", async () => {
    const onSend = vi.fn();
    const contact = contactFixture({ state: "offline", messages: [] });
    setDraft(contact.id, "see you");
    render(<ChatPane {...base} onSend={onSend} contact={contact}
      reconnectContact={{ id: "k1", reachable: true, trust: "verified" }} onReconnect={() => {}} />);
    expect(screen.getByRole("status").textContent).toMatch(/waits here and is sent when you reconnect/);
    // Reconnect is still offered beside it.
    expect(screen.getByRole("button", { name: /Reconnect/ })).toBeTruthy();
    const box = screen.getByRole("textbox", { name: /sent when they're back online/ });
    await userEvent.click(box);
    await userEvent.keyboard("{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
    // A file streams over a live session; it is not something to hold.
    expect(screen.getByRole("button", { name: "Not connected" }).disabled).toBe(true);
  });

  it("marks a waiting message and lets it be deleted before it leaves", async () => {
    const onDiscardQueued = vi.fn();
    const m = { id: "q1", from: "me", text: "later", t: "10:00", ts: "2026-01-01T10:00:00Z", queued: "waiting" };
    render(<ChatPane {...base} onDiscardQueued={onDiscardQueued}
      contact={contactFixture({ state: "offline", messages: [m] })} />);
    expect(screen.getByText("Waiting to send")).toBeTruthy();
    expect(screen.getByText(/sent when Alice is back online/)).toBeTruthy();
    // Waiting goes out by itself: no Send button to press.
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /Delete this unsent message/ }));
    expect(onDiscardQueued).toHaveBeenCalledWith(m);
  });

  it("holds a message written to a key that has since changed until it is sent on purpose", async () => {
    const onSendQueued = vi.fn();
    const m = { id: "q2", from: "me", text: "old key", t: "10:00", ts: "2026-01-01T10:00:00Z", queued: "held" };
    const { rerender } = render(<ChatPane {...base} onSendQueued={onSendQueued}
      contact={contactFixture({ state: "offline", messages: [m] })} />);
    expect(screen.getByText(/safety key changed after you wrote this/)).toBeTruthy();
    const send = () => within(screen.getByRole("log")).getByRole("button", { name: "Send" });
    expect(send().disabled).toBe(true);
    rerender(<ChatPane {...base} onSendQueued={onSendQueued} contact={contactFixture({ messages: [m] })} />);
    await userEvent.click(send());
    expect(onSendQueued).toHaveBeenCalledWith(m);
  });

  it("does not call a key the auto-trust setting accepted verified", () => {
    render(<ChatPane {...base} contact={contactFixture({ codeUnchecked: true })} />);
    expect(screen.getByText("Not compared")).toBeTruthy();
    expect(screen.queryByText("Verified")).toBeNull();
    expect(screen.getByText("Key accepted automatically. Safety code not compared.")).toBeTruthy();
    const label = rowStatusLabel(convFixture({ trust: "verified", codeUnchecked: true }));
    expect(label).toContain("safety code not compared");
    expect(label).not.toMatch(/(^|, )verified/);
  });

  it("marks a name the peer chose for itself", () => {
    render(<ChatPane {...base} contact={contactFixture({ name: "Maman", nameFromPeer: true })} />);
    expect(screen.getByText("Name chosen by them")).toBeTruthy();
    expect(rowStatusLabel(convFixture({ nameFromPeer: true }))).toContain("name chosen by them");
  });

  it("says when only this side has accepted the safety code, and still lets you write", () => {
    render(<ChatPane {...base} contact={contactFixture({ awaitingPeer: true, messages: [] })} />);
    expect(screen.getByRole("status").textContent).toMatch(/Waiting for .+ to check your safety code/);
    expect(screen.getByRole("textbox")).toBeTruthy();
  });

  it("sends on Enter when connected, and not on Shift+Enter", async () => {
    const onSend = vi.fn();
    const contact = contactFixture();
    setDraft(contact.id, "hi");
    render(<ChatPane {...base} onSend={onSend} contact={contact} />);
    const box = screen.getByRole("textbox");
    await userEvent.click(box);
    await userEvent.keyboard("{Shift>}{Enter}{/Shift}");
    expect(onSend).not.toHaveBeenCalled();
    await userEvent.keyboard("{Enter}");
    expect(onSend).toHaveBeenCalledTimes(1);
    expect(getDraft(contact.id)).toBe("");
  });

  it("refuses a second concurrent file send", () => {
    // `FileChunk` carries no transfer id, so two concurrent sends on one
    // conversation interleave on the wire and corrupt both files. The backend
    // refuses the second; the button must not pretend otherwise.
    const { rerender } = render(<ChatPane {...base} contact={contactFixture()} />);
    const clip = () => document.querySelector(".composer-clip");
    expect(clip().disabled).toBe(false);

    rerender(
      <ChatPane {...base} contact={contactFixture()}
        transfers={[{ id: "t1", direction: "outgoing", status: "active", filename: "big.iso", size: 10, received: 1, cancellable: true }]} />,
    );
    expect(clip().disabled).toBe(true);
    expect(clip().getAttribute("title")).toMatch(/Already sending/);
  });

  it("carries the skip-link target on the message box", () => {
    render(<ChatPane {...base} contact={contactFixture()} />);
    expect(screen.getByRole("textbox").id).toBe("composer-input");
  });
});

describe("ChatPane transfers", () => {
  const base = { draft: "", setDraft: () => {}, onSend: () => {}, onStart: () => {} };

  it("offers accept/decline for an incoming offer instead of a progress bar", async () => {
    const onAccept = vi.fn();
    const onDecline = vi.fn();
    const t = { id: "t9", direction: "incoming", status: "awaiting", filename: "notes.txt", size: 100, received: 0 };
    render(
      <ChatPane {...base} contact={contactFixture()} transfers={[t]}
        onAcceptTransfer={onAccept} onDeclineTransfer={onDecline} />,
    );
    await userEvent.click(screen.getByRole("button", { name: "Accept" }));
    expect(onAccept).toHaveBeenCalledWith(t);
    await userEvent.click(screen.getByRole("button", { name: "Decline" }));
    expect(onDecline).toHaveBeenCalledWith(t);
  });

  it("surfaces a failure with its reason rather than a bare percentage", () => {
    render(
      <ChatPane {...base} contact={contactFixture()}
        transfers={[{ id: "t1", direction: "outgoing", status: "failed", filename: "x", size: 10, received: 2, error: "peer disconnected" }]} />,
    );
    expect(screen.getByText("peer disconnected")).toBeTruthy();
  });

  it("cancels through the bridge when asked", async () => {
    const onCancel = vi.fn();
    render(
      <ChatPane {...base} contact={contactFixture()} onCancelTransfer={onCancel}
        transfers={[{ id: "t1", direction: "outgoing", status: "active", filename: "x", size: 10, received: 2, cancellable: true }]} />,
    );
    await userEvent.click(screen.getByRole("button", { name: "Cancel transfer of x" }));
    expect(onCancel).toHaveBeenCalledWith("t1");
  });
});

describe("ChatPane file cards", () => {
  const base = { draft: "", setDraft: () => {}, onSend: () => {}, transfers: [], onStart: () => {} };
  const fileMsg = (over = {}) => ({
    kind: "file", id: "f1", ts: Date.now(), from: "them", name: "holiday.jpg.exe",
    size: "8 MB", progress: 100, t: "12:00", hasPath: true, path: "/dl/holiday.jpg.exe", dir: "/dl",
    ...over,
  });

  it("turns a blocked open into a question, and only runs it after confirmation", async () => {
    const openFile = vi.fn(async (_id, _msg, _reveal, confirm) =>
      confirm ? { opened: true, blocked: null, filename: "holiday.jpg.exe" }
              : { opened: false, blocked: "exe", runs: true, filename: "holiday.jpg.exe" });
    installApi({ openFile });

    render(<ChatPane {...base} contact={contactFixture({ messages: [fileMsg()] })} />);
    await userEvent.click(screen.getByTitle("Open file"));

    // The dialog is the whole point: opening a peer's .exe is running their code.
    expect(await screen.findByRole("dialog", { name: /run as a program/i })).toBeTruthy();
    expect(openFile).toHaveBeenLastCalledWith("chat-1", "f1", false);

    await userEvent.click(screen.getByRole("button", { name: /Run it anyway/ }));
    expect(openFile).toHaveBeenLastCalledWith("chat-1", "f1", false, true);
  });

  // TAURI-06: a type not known to be inert asks too, but honestly — a .docx
  // is not a program, and telling people it is teaches them to click past
  // the warning that matters.
  it("asks before opening a type it cannot vouch for, without calling it a program", async () => {
    const openFile = vi.fn(async (_id, _msg, _reveal, confirm) =>
      confirm ? { opened: true, blocked: null, runs: false, filename: "report.docx" }
              : { opened: false, blocked: "docx", runs: false, filename: "report.docx" });
    installApi({ openFile });

    render(<ChatPane {...base} contact={contactFixture({ messages: [fileMsg({ name: "report.docx" })] })} />);
    await userEvent.click(screen.getByTitle("Open file"));
    const dialog = await screen.findByRole("dialog", { name: /Open this file/i });
    expect(dialog.textContent).toMatch(/\.docx/);
    expect(screen.queryByRole("dialog", { name: /run as a program/i })).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: /Open anyway/ }));
    expect(openFile).toHaveBeenLastCalledWith("chat-1", "f1", false, true);
  });

  it("holds back a file with no extension — an empty kind is still a refusal", async () => {
    const openFile = vi.fn(async () => ({ opened: false, blocked: "", runs: false, filename: "README" }));
    installApi({ openFile });

    render(<ChatPane {...base} contact={contactFixture({ messages: [fileMsg({ name: "README" })] })} />);
    await userEvent.click(screen.getByTitle("Open file"));
    const dialog = await screen.findByRole("dialog", { name: /Open this file/i });
    expect(dialog.textContent).toMatch(/no extension/);
  });

  it("lets the user back out of a blocked open without running anything", async () => {
    const openFile = vi.fn(async () => ({ opened: false, blocked: "exe", runs: true, filename: "x.exe" }));
    installApi({ openFile });

    render(<ChatPane {...base} contact={contactFixture({ messages: [fileMsg()] })} />);
    await userEvent.click(screen.getByTitle("Open file"));
    await screen.findByRole("dialog");
    await userEvent.click(screen.getByRole("button", { name: /Don't open/ }));

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(openFile).toHaveBeenCalledTimes(1);
  });

  it("never gates revealing in the file manager — it launches nothing", async () => {
    const openFile = vi.fn(async () => ({ opened: true, blocked: null, filename: null }));
    installApi({ openFile });

    render(<ChatPane {...base} contact={contactFixture({ messages: [fileMsg()] })} />);
    await userEvent.click(screen.getByTitle("Show in folder"));
    expect(openFile).toHaveBeenCalledWith("chat-1", "f1", true);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("marks a date break as a separator", () => {
    const day = 86400000;
    render(<ChatPane {...base} contact={contactFixture({ messages: [
      { id: "a", ts: Date.now() - 2 * day, from: "them", text: "older", t: "10:00" },
      { id: "b", ts: Date.now(), from: "them", text: "newer", t: "11:00" },
    ] })} />);
    // Without the role a reader announces the date as a stray line of text
    // between two messages, with nothing saying the thread moved to another day.
    const seps = screen.getAllByRole("separator");
    expect(seps.length).toBeGreaterThan(0);
    expect(seps[0].getAttribute("aria-label")).toMatch(/^Messages from /);
  });

  it("says where a received file actually landed", () => {
    render(<ChatPane {...base} contact={contactFixture({ messages: [fileMsg({ dir: "/home/me/Elsewhere" })] })} />);
    // Hardcoding "Downloads" was wrong for anyone who picked another folder, and
    // this card is the only place the app ever says.
    expect(document.body.textContent).toContain("Saved to /home/me/Elsewhere");
  });
});

describe("ChatPane empty states", () => {
  const base = { draft: "", setDraft: () => {}, onSend: () => {}, transfers: [] };

  it("explains the three ways to connect on a first run", async () => {
    const onStart = vi.fn();
    render(<ChatPane {...base} contact={null} isFirstRun onStart={onStart} />);
    expect(screen.getByText(/get you connected/i)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: /Send them an invite link/ }));
    expect(onStart).toHaveBeenCalledWith("invite");
  });

  it("falls back to a plain prompt when there are conversations to pick", () => {
    render(<ChatPane {...base} contact={null} isFirstRun={false} onStart={() => {}} />);
    expect(screen.getByText("Select a conversation")).toBeTruthy();
  });
});

describe("ChatPane image previews", () => {
  const base = { draft: "", setDraft: () => {}, onSend: () => {}, onStart: () => {}, transfers: [] };
  const image = { id: "img-1", kind: "file", from: "them", name: "cat.png", progress: 100, hasPath: true, t: "12:00" };
  const other = (progress) => ({ id: "f-2", kind: "file", from: "me", name: "big.iso", progress, hasPath: false, t: "12:01" });

  it("keeps a thumbnail fetched while another file's progress ticks", async () => {
    // The preview effect re-runs whenever any file card's progress changes.
    // It used to cancel the in-flight fetch on every re-run while leaving the
    // id marked as requested, so the image was never shown at all.
    let resolve;
    const api = installApi({
      filePreview: vi.fn(() => new Promise((r) => { resolve = r; })),
    });
    const { rerender } = render(
      <ChatPane {...base} contact={contactFixture({ messages: [image, other(10)] })} />,
    );
    expect(api.filePreview).toHaveBeenCalledTimes(1);

    rerender(<ChatPane {...base} contact={contactFixture({ messages: [image, other(20)] })} />);
    resolve("data:image/png;base64,AAAA");

    const img = await screen.findByAltText("cat.png");
    expect(img.getAttribute("src")).toBe("data:image/png;base64,AAAA");
    expect(api.filePreview).toHaveBeenCalledTimes(1);
  });

  it("shows each picture as it arrives, newest first, without waiting for the rest", async () => {
    const answers = {};
    installApi({ filePreview: vi.fn((_id, msg) => new Promise((r) => { answers[msg] = r; })) });
    const images = ["old", "mid", "new"].map((id) => ({ ...image, id, name: `${id}.png` }));
    render(<ChatPane {...base} contact={contactFixture({ messages: images })} />);
    expect(Object.keys(answers)).toEqual(["new", "mid"]);
    answers.new("data:image/png;base64,NEW");
    expect(await screen.findByAltText("new.png")).toBeTruthy();
    await waitFor(() => expect(Object.keys(answers)).toEqual(["new", "mid", "old"]));
    expect(screen.queryByAltText("mid.png")).toBeNull();
  });

  it("a delivered file says Delivered, not Sent beside a double tick", () => {
    installApi({});
    const sent = { ...other(100), delivered: false };
    const { rerender } = render(<ChatPane {...base} contact={contactFixture({ messages: [sent] })} />);
    expect(screen.getAllByText("Sent").length).toBeGreaterThan(0);
    rerender(<ChatPane {...base} contact={contactFixture({ messages: [{ ...sent, delivered: true }] })} />);
    expect(screen.queryAllByText("Sent")).toHaveLength(0);
    expect(screen.getAllByText("Delivered").length).toBeGreaterThan(0);
  });

  it("drops a preview that lands after the user switched conversations", async () => {
    const pending = [];
    installApi({ filePreview: vi.fn(() => new Promise((r) => pending.push(r))) });
    const { rerender } = render(
      <ChatPane {...base} contact={contactFixture({ messages: [image] })} />,
    );
    // The other conversation happens to hold a card with the same id; its own
    // fetch stays pending, so anything shown can only be the stale one.
    rerender(<ChatPane {...base} contact={contactFixture({ id: "chat-2", messages: [{ ...image }] })} />);
    pending[0]("data:image/png;base64,STALE");
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByAltText("cat.png")).toBeNull();
  });
});

// UI-11: message text is the peer's. A right-to-left override inside a URL
// made `https://evil.example/‮moc.knab` *display* as a bank's address while
// the link opened the attacker's. A URL now ends at the first format character
// (bidi controls, zero-width characters), so what the link says is all of what
// it opens, and nothing invisible is inside it.
describe("ChatPane links", () => {
  const base = { draft: "", setDraft: () => {}, onSend: () => {}, transfers: [], onStart: () => {} };
  const textMsg = (text) => ({ id: "m", ts: Date.now(), from: "them", text, t: "12:00" });

  it("opens a plain link through the bridge, punctuation left outside it", async () => {
    const openUrl = vi.fn(async () => {});
    installApi({ openUrl });
    render(<ChatPane {...base} contact={contactFixture({ messages: [textMsg("see https://example.com/a.")] })} />);
    const link = screen.getByRole("link");
    expect(link.textContent).toBe("https://example.com/a");
    await userEvent.click(link);
    expect(openUrl).toHaveBeenCalledWith("https://example.com/a");
  });

  for (const [what, ch] of [["RLO", "‮"], ["RLI", "⁧"], ["zero-width space", "​"]]) {
    it(`cuts a link at a ${what} so the text shown is the address opened`, async () => {
      const openUrl = vi.fn(async () => {});
      installApi({ openUrl });
      render(<ChatPane {...base} contact={contactFixture({
        messages: [textMsg(`https://evil.example/${ch}moc.knab`)],
      })} />);
      const link = screen.getByRole("link");
      expect(link.textContent).toBe("https://evil.example/");
      expect(link.getAttribute("href")).toBe("https://evil.example/");
      await userEvent.click(link);
      expect(openUrl).toHaveBeenCalledWith("https://evil.example/");
    });
  }
});

// A listener's thread is where the user goes to find what to give the other
// person. "Waiting for someone to connect" with no address on it was a dead
// end; the card shows the addresses the backend reports, copies exactly what
// it shows, and says plainly when new peers are being refused.
describe("ChatPane while listening", () => {
  const base = { draft: "", setDraft: () => {}, onSend: () => {}, transfers: [], onStart: () => {} };
  const hosting = () => contactFixture({ state: "hosting", placeholder: true, trust: "unverified", messages: [] });

  it("shows where it can be reached, and copies what it shows", async () => {
    let answer;
    installApi({
      myAddresses: () => new Promise((r) => { answer = r; }),
      myInviteLink: "chat-p2p://invite/v2/abc",
    });
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const onDelete = vi.fn();
    render(<ChatPane {...base} contact={hosting()} onDelete={onDelete} />);

    expect(await screen.findByText("Waiting for someone to connect")).toBeTruthy();
    expect(screen.getByText("Looking up your address…")).toBeTruthy();
    answer({ local: "192.168.1.20:12345", external: "203.0.113.5:40000" });
    expect(await screen.findByText("192.168.1.20:12345")).toBeTruthy();
    expect(screen.getByText("203.0.113.5:40000")).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Copy over the internet address" }));
    expect(writeText).toHaveBeenLastCalledWith("203.0.113.5:40000");
    await userEvent.click(screen.getByRole("button", { name: /Copy invite link/ }));
    expect(writeText).toHaveBeenLastCalledWith("chat-p2p://invite/v2/abc");

    await userEvent.click(screen.getByRole("button", { name: /Stop listening/ }));
    expect(onDelete).toHaveBeenCalledTimes(1);
  });

  it("says it is refusing new peers while the door is closed", async () => {
    installApi({ myAddresses: { local: "192.168.1.20:12345", external: null }, myInviteLink: "" });
    render(<ChatPane {...base} contact={hosting()} gateClosed />);
    expect(await screen.findByText("Paused — not accepting new peers")).toBeTruthy();
    // Only the address that exists is offered, and no empty invite button.
    expect(await screen.findByText("192.168.1.20:12345")).toBeTruthy();
    expect(screen.queryByText("Over the internet")).toBeNull();
    expect(screen.queryByRole("button", { name: /Copy invite link/ })).toBeNull();
  });
});

// The bridge sends the newest part of a long conversation and says how many
// messages there are; the pane asks for more only when the reader goes back.
describe("ChatPane long conversations", () => {
  const base = { draft: "", setDraft: () => {}, onSend: () => {}, onStart: () => {}, transfers: [] };
  const msgs = (n) => Array.from({ length: n }, (_, i) => ({ id: `m${i}`, from: "them", text: `t${i}`, t: "12:00" }));

  it("counts what the bridge kept back, and asks for it once the loaded part runs out", async () => {
    installApi({});
    const onLoadEarlier = vi.fn();
    render(<ChatPane {...base} onLoadEarlier={onLoadEarlier}
      contact={contactFixture({ messages: msgs(300), total: 1000 })} />);
    await userEvent.click(screen.getByRole("button", { name: /850 more/ }));
    expect(onLoadEarlier).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: /700 more/ }));
    expect(onLoadEarlier).toHaveBeenCalledWith(450);
  });

  it("notices a new message although the loaded part keeps its size", () => {
    installApi({});
    const { container, rerender } = render(
      <ChatPane {...base} contact={contactFixture({ messages: msgs(300), total: 1000 })} />,
    );
    const thread = container.querySelector(".chat-scroll");
    Object.defineProperty(thread, "scrollHeight", { value: 5000, configurable: true });
    Object.defineProperty(thread, "clientHeight", { value: 500, configurable: true });
    thread.scrollTop = 0;
    fireEvent.scroll(thread);
    rerender(<ChatPane {...base} contact={contactFixture({ messages: msgs(300), total: 1001 })} />);
    expect(screen.getByRole("button", { name: /New messages/ })).toBeTruthy();
  });
});
