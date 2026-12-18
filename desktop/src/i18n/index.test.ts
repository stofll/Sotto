import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { en } from "./en";
import { pt } from "./pt";

// A fresh module per test: the English strings are cached once loaded.
async function i18n() {
  vi.resetModules();
  return import(".");
}

beforeEach(() => { vi.stubGlobal("document", { documentElement: { lang: "ru" } }); });
afterEach(() => { vi.unstubAllGlobals(); });

describe("interface locale", () => {
  it("translates every current interface string into Brazilian Portuguese", () => {
    expect(Object.keys(en).filter((key) => !(key in pt))).toEqual([]);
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

  it("loads the Brazilian Portuguese translations added in 0.5.0", async () => {
    const { getLocale, setLocale, t } = await i18n();
    await setLocale("pt-BR");
    expect(getLocale()).toBe("pt-BR");
    expect(document.documentElement.lang).toBe("pt-BR");
    expect(t("Подготовить кэш")).toBe("Preparar cache");
    expect(t("Замены и шаблоны")).toBe("Substituições e modelos de texto");
    expect(t("фраза-триггер (варианты через |)")).toBe("frase de ativação (variantes separadas por |)");
    expect(t("Многострочный текст шаблона (переносы строк и отступы сохраняются)")).toBe("Texto do modelo com várias linhas (quebras e recuos são preservados)");
  });
});
