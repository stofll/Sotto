// What the overlay shows on its second line — kept apart from how it draws it.
//
// Split out of OverlayApp because what broke was the decision, not the markup:
// «N символов вставлено» was shown on the `whisper-done` event, that is before
// LLM processing and before insertion. The number was counted from the draft
// while the caption asserted something that had not happened yet. Here the
// decision can be covered by a test — frontend tests run without a DOM, there is
// nothing to render the component with.

import { t } from "../i18n";

// Delay only the counter; the processing label stays mounted across phases.
export const POLISHING_LABEL_AFTER_MS = 600;

export type OverlayDetailState =
    | "recording"
    | "processing"
    | "loading"
    | "done"
    | "pasted"
    | "error"
    /// An LLM answer that missed the timeout arrived later and is now in the
    /// history entry; the text pasted before it is not touched.
    | "late";

export type OverlayDetail =
    | { kind: "waveform" }
    | { kind: "progress"; label: string; seconds?: number }
    | { kind: "text"; text: string }
    | { kind: "text"; text: string; warning: string };

export type DeliveryDestination = "paste" | "clipboard" | "history";

export function deliveryLabel(destination: DeliveryDestination | null, length: number | null) {
    if (destination === "history") return t("Текст сохранён в истории");
    if (destination === "clipboard") return t("Текст скопирован в буфер");
    if (destination !== "paste") return t("Готово");
    return length === null ? t("Команда вставки отправлена") : t("На вставку отправлено {p0} симв.", { p0: length });
}

export interface OverlayDetailInput {
    destination: DeliveryDestination | null;
    state: OverlayDetailState;
    /// The length of the text sent for pasting, from `paste-done`. `null` — the
    /// event arrived without it; then we mention the insertion without a number
    /// rather than stay silent.
    pastedLength: number | null;
    /// Time elapsed since `whisper-done`. Meaningful only in the `done` state.
    polishingMs: number;
    errorText: string;
    /// An LLM problem (fallback to local text). Not known before insertion.
    aiProblem: string;
}

/**
 * The recording timer: time elapsed, or — once the length limit has warned —
 * the time left before the recording stops by itself.
 */
export function recordingClock(startedAt: number, stoppedAt: number | null, limitAt: number | null, now: number) {
    const end = stoppedAt ?? now;
    const limited = limitAt !== null && stoppedAt === null;
    const seconds = Math.max(0, limited ? Math.ceil((limitAt - end) / 1000) : Math.floor((end - startedAt) / 1000));
    const text = `${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
    // The seconds recorded, which the text no longer says once it counts down to the limit.
    const elapsed = Math.max(0, Math.floor((end - startedAt) / 1000));
    return { text, limited, elapsed };
}

export function overlayDetail(input: OverlayDetailInput): OverlayDetail {
    const { state, pastedLength, polishingMs, errorText, aiProblem } = input;

    if (state === "recording") return { kind: "waveform" };
    if (state === "processing") return { kind: "progress", label: t("Обрабатываю") };
    if (state === "loading") {
        return { kind: "progress", label: t("Подготавливаю локальную модель") };
    }
    if (state === "error") {
        return { kind: "text", text: errorText || t("Запись не была обработана") };
    }
    if (state === "late") return { kind: "text", text: t("LLM ответила позже — результат в истории") };

    // Transcribed but not inserted yet. On the fast path this is a fraction of a
    // second; when the LLM cleans the text it is tens of seconds, and staying
    // quiet about it read as "the cycle finished and the text was lost".
    if (state === "done") {
        return {
            kind: "progress", label: t("Обрабатываю"),
            ...(polishingMs >= POLISHING_LABEL_AFTER_MS ? { seconds: Math.floor(polishingMs / 1000) } : {}),
        };
    }

    const text = deliveryLabel(input.destination, pastedLength);
    return aiProblem ? { kind: "text", text, warning: aiProblem } : { kind: "text", text };
}
