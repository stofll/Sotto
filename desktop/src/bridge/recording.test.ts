// Vitest tests for the session filtering in `bridge/recording.ts`.
//
// The bridge follows one dictation at a time and has to tell a stale event
// apart from an event for the session it is tracking. Getting that wrong is
// not cosmetic: every terminal event is what moves the shared recording state
// off "processing", so a dropped one leaves the tray and the status bar
// claiming work that finished long ago.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PasteFailure } from "./types";
import type { RecordingState } from "./recording";

type Handler = (payload: unknown) => void;

const handlers = new Map<string, Handler[]>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => undefined),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, cb: (e: { payload: unknown }) => void) => {
    handlers.set(event, [...(handlers.get(event) ?? []), (payload) => cb({ payload })]);
    return () => {};
  },
}));

function emit(event: string, payload: unknown) {
  for (const handler of handlers.get(event) ?? []) handler(payload);
}

// `on()` resolves through the mocked `listen`, so the subscriptions are only
// in place after the microtask queue drains.
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

async function subscribe() {
  const mod = await import("./recording");
  const states: RecordingState[] = [];
  mod.onRecordingStateChange((state) => states.push(state));
  await flush();
  return states;
}

beforeEach(() => {
  handlers.clear();
  vi.resetModules();
  (globalThis as { window?: object }).window = {
    __TAURI_INTERNALS__: {},
    setTimeout: (fn: () => void, ms: number) => setTimeout(fn, ms),
    clearTimeout: (id: unknown) => clearTimeout(id as never),
  };
});

afterEach(() => {
  delete (globalThis as { window?: unknown }).window;
  vi.restoreAllMocks();
});

describe("recording bridge session routing", () => {
  it.each([
    ["whisper-cancelled", 8, "idle"],
    ["whisper-empty", 8, "idle"],
    ["paste-failed", { session_id: 8, message: "paste failed", history_id: 42 } satisfies PasteFailure, "error"],
  ] as const)("settles the active session after %s", async (event, payload, expected) => {
    const states = await subscribe();
    emit("recording-started", 8);
    emit("recording-stopped", 8);
    emit("whisper-started", 8);
    emit(event, payload);
    expect(states).toEqual(["recording", "processing", expected]);
  });

  it("keeps other observers subscribed when one leaves during recording", async () => {
    const states = await subscribe();
    const { onRecordingStateChange } = await import("./recording");
    const observer = vi.fn();
    const unsubscribe = onRecordingStateChange(observer);
    emit("recording-started", 8);
    unsubscribe();
    emit("recording-stopped", 8);
    expect(observer).toHaveBeenCalledExactlyOnceWith("recording");
    expect(states).toEqual(["recording", "processing"]);
  });

  it("accepts a scoped event when no session is being tracked", async () => {
    // A window opened midway through a dictation never saw `recording-started`
    // and so has no id to compare against. There is no newer session to
    // protect here, and refusing the event strands the UI in "processing".
    const states = await subscribe();

    emit("recording-stopped", 7);
    expect(states).toEqual(["processing"]);

    emit("paste-done", { session_id: 7, length: 12 });
    expect(states).toEqual(["processing", "done"]);
  });

  it("ignores an event from a session other than the tracked one", async () => {
    const states = await subscribe();

    emit("recording-started", 8);
    expect(states).toEqual(["recording"]);

    emit("paste-done", { session_id: 7, length: 12 });
    expect(states).toEqual(["recording"]);
  });

  it("advances the state and releases the id on the same terminal event", async () => {
    // Both halves are the contract of one event. They used to live in two
    // separate `listen` registrations, whose invocation order nothing
    // guarantees — and in the losing order the reset ran first and the state
    // transition was then discarded as stale.
    const states = await subscribe();

    emit("recording-started", 8);
    emit("whisper-done", { session_id: 8, text: "привет" });
    expect(states).toEqual(["recording", "processing"]);
    // The LLM pass still belongs to session 8; another session cannot finish it.
    emit("paste-done", { session_id: 7, length: 12 });
    expect(states).toEqual(["recording", "processing"]);

    emit("paste-done", { session_id: 8, length: 6 });
    expect(states).toEqual(["recording", "processing", "done"]);
    // Once finished, accept a session whose start this window did not observe.
    emit("recording-stopped", 9);
    expect(states).toEqual(["recording", "processing", "done", "processing"]);
  });

  it("preserves the active cycle when another start is refused", async () => {
    const states = await subscribe();

    emit("recording-started", 8);
    emit("whisper-failed", { message: "Идёт транскрипция файла" });

    expect(states).toEqual(["recording"]);
    emit("paste-done", { session_id: 9, length: 12 });
    expect(states).toEqual(["recording"]);
    emit("recording-stopped", 8);
    expect(states).toEqual(["recording", "processing"]);
  });

  it("reports a hotkey error only when no dictation is active", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const states = await subscribe();
    emit("recording-started", 8);
    emit("hotkey-error", "shortcut conflict");
    emit("whisper-cancelled", 8);
    emit("hotkey-error", "shortcut conflict");
    expect(states).toEqual(["recording", "idle", "error"]);
  });

  it("keeps recording through model events and finishes after a scoped error", async () => {
    const states = await subscribe();
    emit("recording-started", 8);
    emit("whisper-loading", "tiny");
    emit("whisper-ready", "tiny");
    expect(states).toEqual(["recording"]);
    emit("whisper-failed", { session_id: 8, message: "capture failed" });
    expect(states).toEqual(["recording", "error"]);
    emit("recording-stopped", 9);
    expect(states).toEqual(["recording", "error", "processing"]);
    emit("recording-started", 9);
    emit("whisper-cancelled", 8);
    emit("recording-stopped", 9);
    emit("paste-done", { session_id: 9 });
    expect(states).toEqual(["recording", "error", "processing", "recording", "processing", "done"]);
  });

  it("leaves model loading when the Rust model becomes ready", async () => {
    const states = await subscribe();
    emit("whisper-loading", "tiny");
    expect(states).toEqual(["loading"]);
    emit("whisper-ready", "tiny");
    expect(states).toEqual(["loading", "idle"]);
  });
});
