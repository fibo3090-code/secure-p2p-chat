// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HistoryBanner } from "./HistoryBanner.jsx";

const issue = { error: "Unsupported history version: 9.0", path: "/data/history.json.enc" };

describe("HistoryBanner", () => {
  it("says saving is blocked and names the file", () => {
    render(<HistoryBanner issue={issue} onSetAside={() => {}} />);
    expect(screen.getByRole("alert").textContent).toMatch(/could not be read/);
    expect(screen.getByRole("alert").textContent).toMatch(/nothing is being saved over it/);
    expect(screen.getByText("/data/history.json.enc")).toBeTruthy();
  });

  it("says when messages are no longer saved, with nothing to start over", () => {
    const unsaved = { error: null, save_error: "disk full", close_warned: false, path: issue.path };
    const { rerender } = render(<HistoryBanner issue={unsaved} onSetAside={() => {}} />);
    expect(screen.getByRole("alert").textContent).toMatch(/not being saved/);
    expect(screen.getByRole("alert").textContent).toMatch(/disk full/);
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByRole("alert").textContent).not.toMatch(/Close the window again/);
    // A close was held back: say what the next one does.
    rerender(<HistoryBanner issue={{ ...unsaved, close_warned: true }} onSetAside={() => {}} />);
    expect(screen.getByRole("alert").textContent).toMatch(/Close the window again to quit without saving/);
  });

  it("asks for confirmation before starting over", async () => {
    const onSetAside = vi.fn(async () => {});
    render(<HistoryBanner issue={issue} onSetAside={onSetAside} />);
    await userEvent.click(screen.getByRole("button", { name: /Start a new history/ }));
    expect(onSetAside).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: /Yes, start new/ }));
    expect(onSetAside).toHaveBeenCalledTimes(1);
  });
});
