import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A fresh module per test: the English strings are cached once loaded.
async function i18n() {
  vi.resetModules();
  return import(".");
}

beforeEach(() => { vi.stubGlobal("document", { documentElement: { lang: "ru" } }); });
afterEach(() => { vi.unstubAllGlobals(); });

describe("interface locale", () => {
  it("uses the current decimal separator even after switching back", async () => {
    const { formatDecimal, setLocale } = await i18n();
    for (const [locale, expected] of [["fr", "1,50"], ["ja", "1.50"], ["fr", "1,50"]] as const) {
      await setLocale(locale);
      expect(formatDecimal(1.5, 2)).toBe(expected);
    }
  });
  it.each([
    ["de-AT", "de"], ["fr_CA", "fr"], ["pt", "pt-BR"], ["pt-PT", "pt-PT"],
    ["zh-TW", "zh-Hant"], ["zh-Hans-HK", "zh-Hans"], ["zh-HK", "zh-Hant"],
    ["uk-UA", "uk"], ["xx", "en"],
  ])("resolves %s to %s", async (tag, expected) => {
    vi.stubGlobal("navigator", { languages: [tag] });
    expect((await i18n()).detectLocale()).toBe(expected);
  });

  it("loads every language without changing dictation text", async () => {
    const { LOCALES, setLocale, t } = await i18n();
    expect(LOCALES).toHaveLength(18);
    for (const locale of LOCALES) {
      await setLocale(locale);
      expect(document.documentElement.lang).toBe(locale);
      if (locale !== "ru") expect(t("Сохранить")).not.toBe("Сохранить");
      expect(t("Не удалось сохранить ключ: {p0}", { p0: "Example 123" })).toContain("Example 123");
    }
  });

  it("uses the chosen language's plural categories", async () => {
    const { setLocale, tPlural } = await i18n();
    const days = (n: number) => tPlural(n, ["день", "дня", "дней"]);
    await setLocale("pl");
    expect([1, 2, 5].map(days)).toEqual(["dzień", "dni", "dni"]);
    await setLocale("uk");
    expect([1, 22, 11].map(days)).toEqual(["день", "дні", "днів"]);
    await setLocale("ja");
    expect(days(2)).toBe("日");
  });
  it("applies English only once its strings have loaded", async () => {
    const { getLocale, setLocale, t } = await i18n();
    const switching = setLocale("en");
    expect(getLocale()).toBe("ru");
    expect(t("Сохранить")).toBe("Сохранить");
    await switching;
    expect(getLocale()).toBe("en");
    expect(t("Сохранить")).toBe("Save");
  });

  it("keeps the latest choice when English arrives after a switch back", async () => {
    const { getLocale, setLocale } = await i18n();
    const english = setLocale("en");
    await setLocale("ru");
    await english;
    expect(getLocale()).toBe("ru");
  });
});
