// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { config } from "../../../tests/ui/harness/config";
import switches from "../../../tests/ui/harness/cleanup-switches.json";
import type { SaveConfigChange } from "../bridge/config";
import type { ConfigResult, TextFormattingConfig } from "../bridge/types";
import { setLocale, type Locale } from "../i18n";
import { TextPage } from "./TextPage";

beforeEach(() => {
  mockIPC(command => {
    if (command === "parasite_sets") return [];
    if (command === "preview_format") return { formatted: "" };
    if (command === "preview_replacements") return { matched_rules: [] };
    throw new Error(`Unexpected command: ${command}`);
  });
});

afterEach(async () => {
  cleanup();
  clearMocks();
  localStorage.clear();
  await setLocale("ru");
  document.documentElement.removeAttribute("data-theme");
});

async function openCleanup(
  initial: Partial<TextFormattingConfig> = {},
  locale: Locale = "ru",
  theme: "dark" | "light" = "dark",
) {
  await setLocale(locale);
  document.documentElement.dataset.theme = theme;
  const user = userEvent.setup();
  let current: ConfigResult = structuredClone({
    ...config, theme, ui_language: locale, text_formatting: { ...config.text_formatting, ...initial },
  });
  const save = vi.fn<SaveConfigChange>(async change => {
    const patch = typeof change === "function" ? change(current) : change;
    current = { ...current, text_formatting: { ...current.text_formatting, ...patch.text_formatting } };
    return current;
  });

  function Editor() {
    const [saved, setSaved] = useState(current);
    const onConfigChanged: SaveConfigChange = async change => {
      const result = await save(change);
      if (result) setSaved(result);
      return result;
    };
    return (
      <TextPage config={saved} onConfigChanged={onConfigChanged}
        previewDraft={null} onPreviewDraftChange={() => {}}/>
    );
  }

  const view = render(<StrictMode><Editor /></StrictMode>);
  await user.click(screen.getByRole("button", { name: locale === "ru" ? /^Очистка/ : /^Cleanup/ }));
  return {
    user, save,
    remount: () => view.rerender(<StrictMode><Editor key="restored" /></StrictMode>),
  };
}

it("keeps pause cleanup opt-in", async () => {
  await openCleanup();
  const toggle = screen.getByRole("button", { name: "Убирать многоточия пауз" });
  expect(toggle.getAttribute("aria-pressed")).toBe("false");
});

it("keeps pause cleanup off when a legacy profile lacks the flag", async () => {
  const legacy = structuredClone(config);
  Reflect.deleteProperty(legacy.text_formatting, "normalize_ellipsis");
  const user = userEvent.setup();
  render(<TextPage config={legacy} onConfigChanged={vi.fn()} previewDraft={null} onPreviewDraftChange={vi.fn()}/>);
  await user.click(screen.getByRole("button", { name: /^Очистка/ }));
  expect(screen.getByRole("button", { name: "Убирать многоточия пауз" }).getAttribute("aria-pressed")).toBe("false");
});

describe.each(["ru", "en"] as const)("cleanup in %s", locale => {
  describe.each(["dark", "light"] as const)("%s theme", theme => {
    it.each(switches)("retries $key without writing other flags", async entry => {
      const { user, save, remount } = await openCleanup({ [entry.key]: true }, locale, theme);
      const name = entry[locale];
      const toggle = screen.getByRole("button", { name, pressed: true });
      const patch = { text_formatting: { [entry.key]: false } };

      // The window reports a rejected write by returning null and keeping the last config.
      save.mockResolvedValueOnce(null);
      await user.click(toggle);
      expect(save).toHaveBeenCalledExactlyOnceWith(patch);
      expect(toggle.getAttribute("aria-pressed")).toBe("true");
      expect(document.activeElement).toBe(toggle);

      await user.keyboard(" ");
      expect(save).toHaveBeenCalledTimes(2);
      expect(save).toHaveBeenLastCalledWith(patch);
      expect(toggle.getAttribute("aria-pressed")).toBe("false");
      remount();
      expect(screen.getByRole("button", { name, pressed: false })).not.toBe(toggle);
    });
  });
});

it("reconciles both flags of a partially enabled group", async () => {
  const { user, save } = await openCleanup({ remove_fillers: true, remove_duplicates: false });
  const toggle = screen.getByRole("button", { name: "Убирать запинки и повторы", pressed: true });
  for (const enabled of [false, true]) {
    await user.click(toggle);
    expect(save).toHaveBeenLastCalledWith({
      text_formatting: { remove_fillers: enabled, remove_duplicates: enabled },
    });
    expect(toggle.getAttribute("aria-pressed")).toBe(String(enabled));
  }
});

it.each([
  ["Без точки в конце", true],
  ["Как в чате: строчные, без точки", false],
] as const)("saves both sentence flags for %s", async (name, capitalize) => {
  const { user, save } = await openCleanup();
  const original = screen.getByRole("button", { name: "Заглавные и точка", pressed: true });
  const choice = screen.getByRole("button", { name, pressed: false });
  await user.click(choice);
  expect(save).toHaveBeenCalledExactlyOnceWith({
    text_formatting: { capitalize_sentences: capitalize, final_punctuation: false },
  });
  expect(original.getAttribute("aria-pressed")).toBe("false");
  expect(choice.getAttribute("aria-pressed")).toBe("true");
});
