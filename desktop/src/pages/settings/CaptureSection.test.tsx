import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setLocale } from "../../i18n";
import { HotkeyDisplay } from "./CaptureSection";

afterEach(async () => {
  await setLocale("ru");
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe.each(["ru", "en"] as const)("saved shortcut hints (%s)", (locale) => {
  const numLock = locale === "ru" ? "Срабатывает при включённом NumLock" : "Works only with Num Lock on";
  const permission = locale === "ru"
    ? "Требует разрешения в «Универсальном доступе» macOS"
    : "Requires macOS Accessibility permission";

  it.each(["windows", "darwin", "linux"])("shows only relevant hints on %s", async (platform) => {
    vi.stubEnv("TAURI_ENV_PLATFORM", platform);
    vi.stubGlobal("document", { documentElement: { lang: "ru" } });
    await setLocale(locale);

    for (const hotkey of ["numpad0", "alt+numpaddecimal", "numpadadd", "ctrl+shift+f5", "rctrl"]) {
      const markup = renderToStaticMarkup(
        <HotkeyDisplay hotkey={hotkey} onConfigChanged={async () => null} />,
      );
      const needsNumLock = hotkey === "numpad0" || hotkey === "alt+numpaddecimal";
      expect(markup, hotkey).toContain(`aria-label="${locale === "ru" ? "Изменить" : "Change"}"`);
      expect(markup.includes(numLock), hotkey).toBe(platform === "windows" && needsNumLock);
      expect(markup.includes(permission), hotkey).toBe(platform === "darwin" && hotkey === "rctrl");
    }
  });
});
