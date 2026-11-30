import { expect, it, vi } from "vitest";
import { saveConfig, type ReplacementBaseline } from "./config";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("./invoke", () => ({ invoke }));

it("forwards the replacement snapshot separately from the configuration patch", async () => {
  const baseline: ReplacementBaseline = [null, { legacy: "Old spelling" }];
  const patch = { replacement_rules: [], replacements: {} };
  const saved = { ...patch, theme: "dark" };
  invoke.mockResolvedValue(saved);

  expect(await saveConfig(patch, baseline)).toEqual(saved);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("save_config", { patch, replacementBaseline: baseline });
});
