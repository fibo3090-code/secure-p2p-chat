// @vitest-environment jsdom
// Switching language re-renders what is on screen, including the memoised
// rows whose by-value equality would otherwise keep the old language.
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import { I18nProvider, useT } from "./I18n.jsx";
import { setLanguage, getLanguage } from "./index.js";
import { memo } from "react";

const Row = memo(function Row() {
  const { t } = useT();
  return <span>{t("Send")}</span>;
}, () => true);

function Rich() {
  const { tj } = useT();
  return <p>{tj("Delete {name} from your contacts? This can't be undone.", { name: <strong>Alice</strong> })}</p>;
}

describe("I18nProvider", () => {
  const start = getLanguage();
  afterEach(() => act(() => setLanguage(start)));

  it("re-renders memoised consumers when the language changes", () => {
    act(() => setLanguage("en"));
    render(<I18nProvider><Row /></I18nProvider>);
    expect(screen.getByText("Send")).toBeTruthy();
    act(() => setLanguage("fr"));
    expect(screen.getByText("Envoyer")).toBeTruthy();
  });

  it("places markup where the translation puts its placeholder", () => {
    act(() => setLanguage("fr"));
    const { container } = render(<I18nProvider><Rich /></I18nProvider>);
    expect(container.querySelector("strong").textContent).toBe("Alice");
    expect(container.textContent).toBe("Supprimer Alice de vos contacts ? Cette action est irréversible.");
  });
});
