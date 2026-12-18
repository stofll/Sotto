import { expect, it, vi } from "vitest";
import { saveConfig, type ReplacementBaseline } from "./config";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("./invoke", () => ({ invoke }));

it("keeps decision metadata out of persistent settings", async () => {
  const patch = { telemetry_enabled: false };
  const telemetryDecision = { source: "first_dictation", ui_language: "en" } as const;
  await saveConfig(patch, undefined, telemetryDecision);
  expect(invoke).toHaveBeenCalledWith("save_config", { patch, telemetryDecision });
  invoke.mockClear();
  await saveConfig(patch);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("save_config", { patch });
  invoke.mockClear();
});

it("forwards the replacement snapshot separately from the configuration patch", async () => {
  const baseline: ReplacementBaseline = [null, { legacy: "Old spelling" }];
  const patch = { replacement_rules: [], replacements: {} };
  const saved = { ...patch, theme: "dark" };
  invoke.mockResolvedValue(saved);

  expect(await saveConfig(patch, baseline)).toEqual(saved);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("save_config", { patch, replacementBaseline: baseline });
});
