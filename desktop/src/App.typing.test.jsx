// @vitest-environment jsdom
//
// Typing re-renders the shell, which owns the draft. The conversation list is
// memoised row by row so that a keystroke costs the same with one conversation
// as with a thousand; that only holds while every prop a row compares is stable.

import { it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

const seen = vi.hoisted(() => ({ api: {}, real: null, avatars: 0 }));
vi.mock("./lib/bridge.js", async (importOriginal) => {
  const actual = await importOriginal();
  seen.real = actual.api;
  return { ...actual, api: seen.api, onBridge: async () => () => {} };
});
vi.mock("./components/ui.jsx", async (importOriginal) => {
  const actual = await importOriginal();
  const Avatar = (props) => { if (props.name === "Bob") seen.avatars++; return <actual.Avatar {...props} />; };
  return { ...actual, Avatar };
});

import App from "./App.jsx";
import { stubApi } from "./test/render.jsx";

it("a keystroke does not re-render the rows of the conversation list", async () => {
  const at = new Date().toISOString();
  const conv = (id, title) => ({ id, title, last: "hello", connected: true, verified: true, messages: 1, unread: 0, last_at: at, kind: "dm", transport: "direct" });
  Object.assign(seen.api, stubApi(seen.real, {
    authStatus: { state: "ready", name: "Maya", min_password_len: 12, error: null, fingerprint: "ab".repeat(32) },
    listConversations: [conv("a", "Alice"), conv("b", "Bob")],
    listTransfers: [], pendingFingerprint: null, lockState: false, partyList: [],
    getConversation: {
      id: "a", title: "Alice", peer_fingerprint: "ab".repeat(32), participants: [], created_at: at, is_host_placeholder: false,
      messages: [{ id: "m1", from_me: false, content: { type: "text", text: "hi from Alice" }, timestamp: at }], kind: "dm", transport: "direct",
    },
  }));
  render(<App />);
  await userEvent.click(await screen.findByRole("option", { name: /Alice/ }));
  await screen.findByText("hi from Alice");
  const before = seen.avatars;
  expect(before).toBeGreaterThan(0);
  await userEvent.type(document.getElementById("composer-input"), "hello there");
  expect(seen.avatars).toBe(before);
});
