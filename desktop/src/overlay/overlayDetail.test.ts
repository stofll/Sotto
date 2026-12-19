// What the overlay is entitled to assert in each phase of the cycle.
//
// The regression this file exists for: «N символов вставлено» was shown on
// `whisper-done`, that is before LLM processing and before insertion. With a slow
// model the overlay announced completion, hid itself after 1.8 s, and the text
// arrived some twenty seconds later — into nothing.

import { describe, expect, it } from "vitest";
import { overlayDetail, recordingClock } from "./overlayDetail";

const base = {
    destination: "paste" as const,
    pastedLength: null as number | null,
    polishingMs: 0,
    errorText: "",
    aiProblem: "",
};

describe("overlayDetail", () => {
    it.each([null, 128])("не обещает приём текста после отправки Ctrl+V (%s)", (pastedLength) => {
        const detail = overlayDetail({ ...base, state: "pasted", pastedLength });
        expect(detail).toEqual({ kind: "text", text: pastedLength === null ? "Команда вставки отправлена" : "На вставку отправлено 128 симв." });
    });

    it("ничего не обещает, пока текст только распознан", () => {
        const detail = overlayDetail({ ...base, state: "done", pastedLength: 42 });
        // Even when the length is known from somewhere, in this phase it is not
        // about the insertion.
        expect(detail.kind).toBe("progress");
        expect(JSON.stringify(detail)).not.toContain("42");
    });

    // The numbers here are literal on purpose rather than derived from
    // POLISHING_LABEL_AFTER_MS: a test that imports the constant and counts from
    // it travels along with it and stops asserting anything. A mutation run
    // caught exactly that — zeroing the threshold did not fail the test.
    it.each([200, 599])("на %i мс ещё не показывает счётчик обработки", (polishingMs) => {
        const detail = overlayDetail({ ...base, state: "done", polishingMs });
        expect(detail).toEqual({ kind: "progress", label: "Обрабатываю" });
    });

    it.each([600, 900])("на %i мс показывает счётчик до первой полной секунды", (polishingMs) => {
        const detail = overlayDetail({ ...base, state: "done", polishingMs });
        expect(detail).toEqual({ kind: "progress", label: "Обрабатываю", seconds: 0 });
    });

    it("на медленной модели показывает, сколько уже ждёт", () => {
        const detail = overlayDetail({ ...base, state: "done", polishingMs: 7400 });
        expect(detail.kind).toBe("progress");
        // Seconds round down: 7.4 s is "7 s", not "8 s".
        expect("seconds" in detail && detail.seconds).toBe(7);
    });

    it("счётчик символов появляется только после вставки", () => {
        const detail = overlayDetail({ ...base, state: "pasted", pastedLength: 128 });
        expect(detail.kind).toBe("text");
        expect("text" in detail && detail.text).toContain("128");
    });

    it("вставка без длины в событии не молчит, а говорит без числа", () => {
        const detail = overlayDetail({ ...base, state: "pasted", pastedLength: null });
        expect(detail.kind).toBe("text");
        expect("text" in detail && detail.text.length).toBeGreaterThan(0);
    });

    it.each([
        ["clipboard", "Текст скопирован в буфер"],
        ["history", "Текст сохранён в истории"],
        [null, "Готово"],
    ] as const)("не объявляет вставку для %s", (destination, text) => {
        expect(overlayDetail({ ...base, state: "pasted", destination, pastedLength: 42, aiProblem: "LLM" }))
            .toEqual({ kind: "text", text, warning: "LLM" });
    });

    it("нулевая длина — это ноль, а не «неизвестно»", () => {
        const detail = overlayDetail({ ...base, state: "pasted", pastedLength: 0 });
        expect("text" in detail && detail.text).toContain("0");
    });

    it("проблема LLM показывается рядом со вставкой, не вместо неё", () => {
        const detail = overlayDetail({
            ...base,
            state: "pasted",
            pastedLength: 10,
            aiProblem: "Лимит LLM",
        });
        expect("text" in detail && detail.text).toContain("10");
        expect("warning" in detail && detail.warning).toBe("Лимит LLM");
    });

    it("ошибка вытесняет всё остальное", () => {
        const detail = overlayDetail({
            ...base,
            state: "error",
            errorText: "Модель не загрузилась",
        });
        expect(detail).toEqual({ kind: "text", text: "Модель не загрузилась" });
    });

    it("ошибка без текста всё равно объясняет, что произошло", () => {
        const detail = overlayDetail({ ...base, state: "error" });
        expect("text" in detail && detail.text.length).toBeGreaterThan(0);
    });

    it("запись рисует уровень, распознавание — полосу", () => {
        expect(overlayDetail({ ...base, state: "recording" })).toEqual({ kind: "waveform" });
        expect(overlayDetail({ ...base, state: "processing" })).toEqual({ kind: "progress", label: "Обрабатываю" });
    });
});

describe("recording clock", () => {
  it("counts up until the limit warns, then down to the stop", () => {
    expect(recordingClock(0, null, null, 65_400)).toEqual({ text: "01:05", limited: false, elapsed: 65 });
    expect(recordingClock(0, null, 900_000, 600_000)).toEqual({ text: "05:00", limited: true, elapsed: 600 });
    expect(recordingClock(0, null, 900_000, 899_100)).toEqual({ text: "00:01", limited: true, elapsed: 899 });
    expect(recordingClock(0, null, 900_000, 905_000)).toEqual({ text: "00:00", limited: true, elapsed: 905 });
  });

  it("shows the recorded length once the recording has stopped", () => {
    expect(recordingClock(0, 900_000, 900_000, 950_000)).toEqual({ text: "15:00", limited: false, elapsed: 900 });
  });
});
