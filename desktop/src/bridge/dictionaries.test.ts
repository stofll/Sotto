import { beforeEach, describe, expect, it, vi } from "vitest";
import { analyzeDictionary, checkDictionaryText, exportDictionarySet, getDictionaryPresets, getParasiteSets } from "./dictionaries";
import type { TextFormattingConfig } from "./types";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("./invoke", () => ({ invoke }));
beforeEach(() => { invoke.mockReset(); });

describe("dictionary bridge", () => {
  it("returns the complete built-in contents without changing configuration", async () => {
    invoke.mockResolvedValue([["development", ["Rust", "Claude Code"]]]);
    expect(await getDictionaryPresets()).toEqual([["development", ["Rust", "Claude Code"]]]);
    expect(invoke).toHaveBeenCalledExactlyOnceWith("dictionary_presets");
  });
  it("hands over the built-in parasite sets so settings can show them", async () => {
    const sets = [{ id: "ru", language: "ru", words: ["ну", "типа"], default_on: true }];
    invoke.mockResolvedValue(sets);
    expect(await getParasiteSets()).toEqual(sets);
    expect(invoke).toHaveBeenCalledExactlyOnceWith("parasite_sets");
  });
  it("checks the unsaved candidate and preserves conflict and support metadata", async () => {
    const formatting = { dictionary_sets: [{ id: "a", name: "Work", description: "", enabled: true, words: ["Node", "Rust", "rust"] }], dictionary_spellings: [] } as unknown as TextFormattingConfig;
    const result = { effective_count: 2, conflicts: [{ key: "rust", variants: ["Rust", "rust"], selected: null }], unsupported_words: ["Node"] };
    invoke.mockResolvedValue(result);
    expect(await analyzeDictionary(formatting)).toEqual(result);
    expect(invoke).toHaveBeenCalledExactlyOnceWith("analyze_dictionary", { formatting });
  });
  it("returns the correction route chosen by the local formatter", async () => {
    const matches = [{ from: "ишью", to: "issue", count: 1, exact: true }];
    invoke.mockResolvedValue(matches);
    expect(await checkDictionaryText("создадим ишью", ["issue"], true)).toEqual(matches);
    expect(invoke).toHaveBeenCalledWith("check_dictionary_text", { text: "создадим ишью", words: ["issue"], builtin: true });
  });
  it("propagates load and analysis failures so the UI can retry", async () => {
    invoke.mockRejectedValue(new Error("offline"));
    await expect(getDictionaryPresets()).rejects.toThrow("offline");
    await expect(analyzeDictionary({} as TextFormattingConfig)).rejects.toThrow("offline");
  });
  it("preserves native save cancellation instead of reporting it as an export", async () => {
    const content = JSON.stringify({ version: 1, name: "Terms", description: "", words: ["Миокард"] });
    invoke.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    expect(await exportDictionarySet(content)).toBe(false);
    expect(await exportDictionarySet(content)).toBe(true);
    expect(invoke).toHaveBeenLastCalledWith("export_dictionary_set", { content });
  });
  it("propagates export failures without converting them to cancellation", async () => {
    invoke.mockRejectedValue(new Error("permission denied"));
    await expect(exportDictionarySet("{}")).rejects.toThrow("permission denied");
  });
});
