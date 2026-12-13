import { describe, expect, it } from "vitest";
import { actualModelLabel, dictationControls } from "./runtimePresentation";

describe("runtime presentation", () => {
  it("waits for the desktop assignment and updates after the grant", () => {
    const input = { wayland: true, shortcut: null, shortcut_failed: false, paste_granted: false };
    const pending = dictationControls(null, input);
    expect(pending.keys).toEqual([]);
    expect(pending.shortcutNotice).toBeTruthy();
    expect(pending.grantRequired).toBe(true);
    expect(pending.manualHint).toBeTruthy();
    const active = dictationControls(null, { ...input, shortcut: "Super + F9", paste_granted: true });
    expect(active.keys).toEqual(["Super + F9"]);
    expect(active.shortcutNotice).toBeNull();
    expect(active.grantRequired).toBe(false);
    expect(active.manualHint).toBe("");
  });

  it("prefers the actually loaded GigaAM model over persisted turbo", () => {
    const runtime = { loaded_model: "gigaam-v3", engine: "sherpa-onnx" };
    expect(actualModelLabel(runtime, "turbo")).toBe("gigaam-v3");
  });

  it("does not invent a model while the engine is unloaded", () => {
    expect(actualModelLabel({ loaded_model: null }, "Модель не загружена")).toBe("Модель не загружена");
  });

  it("uses the effective cloud STT route instead of a stale local model", () => {
    const runtime = {
      loaded_model: "gigaam-v3",
      engine: "sherpa-onnx",
      device: "cpu",
      active_model: "whisper-1",
      active_engine: "cloud-stt",
      active_device: "cloud",
    };

    expect(actualModelLabel(runtime, "Модель не загружена")).toBe("whisper-1");
  });

  it("does not fall back to a stale local model when cloud STT is unconfigured", () => {
    const runtime = { loaded_model: "gigaam-v3", active_model: null, active_engine: "cloud-stt", active_device: "cloud" };
    expect(actualModelLabel(runtime, "Модель не загружена")).toBe("Модель не загружена");
  });
});
