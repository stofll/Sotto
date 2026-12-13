import { useEffect, useRef, useState } from "react";
import type { LinuxInput } from "../../bridge/types";
import { invoke, on } from "../../bridge";
import { confirmAction } from "../../components/ConfirmDialog";
import { Segmented } from "../../components/Shell";
import { Icon } from "../../components/Icon";
import { Hint } from "../../components/Hint";
import { t, useLocale } from "../../i18n";
import {
  canonicalHotkeyCombo,
  DEFAULT_HOTKEY,
  defaultHotkey,
  dependsOnNumLock,
  formatHotkeyCombo,
  hotkeyParts,
  isHotkeyModifier,
  isMacOS,
  isNativeTrigger,
  mouseTriggerToken,
  nativeTrigger,
  normalizeHotkeyKey,
  standaloneRightModifierToken,
  supportsNativeTriggers,
} from "../../hotkey";
import type { ConfigChanged } from "./controls";

function holdWarning(hotkey: string) {
  const trigger = nativeTrigger(hotkey);
  return trigger?.startsWith("r")
    ? t("Запись начнётся сразу при нажатии {key}, даже если вы используете эту клавишу в сочетании с другими.", { key: hotkeyParts(hotkey)[0] })
    : "";
}

function assignmentWarning(hotkey: string, hold: boolean) {
  const trigger = nativeTrigger(hotkey);
  switch (trigger) {
    case "mousemiddle": return t("Средняя кнопка будет запускать диктовку. Открывать ссылки и закрывать вкладки этой кнопкой больше не получится.");
    case "mouse4": return t("Mouse 4 будет запускать диктовку. Переход назад этой кнопкой перестанет работать.");
    case "mouse5": return t("Mouse 5 будет запускать диктовку. Переход вперёд этой кнопкой перестанет работать.");
  }
  const altGr = trigger === "ralt" && !isMacOS()
    ? t("На некоторых раскладках Right Alt работает как AltGr. При вводе специальных символов возможен случайный запуск диктовки.")
    : "";
  return [altGr, hold && holdWarning(hotkey)].filter(Boolean).join(" ");
}

export function HotkeyDisplay({ hotkey, linuxInput, recordingMode, fallback = DEFAULT_HOTKEY, onConfigChanged }: {
  hotkey?: string;
  linuxInput?: LinuxInput;
  recordingMode?: string;
  fallback?: string;
  onConfigChanged: ConfigChanged;
}) {
  const nativeAllowed = linuxInput ? !linuxInput.wayland : supportsNativeTriggers();
  const [editing, setEditing] = useState(false);
  const [value, setValue] = useState(hotkey || fallback);
  const [recording, setRecording] = useState(false);
  const [pressedKeys, setPressedKeys] = useState<Set<string>>(new Set());
  const pressedRef = useRef<Set<string>>(new Set());
  const pendingRightModRef = useRef<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);

  // Sync local value when the persisted hotkey changes (e.g. config reload).
  useEffect(() => {
    if (!editing) setValue(hotkey || fallback);
  }, [hotkey, fallback, editing]);

  const field = useRef<HTMLInputElement>(null);
  const validated = useRef<string | null>(null);
  const [savedError, setSavedError] = useState("");
  const locale = useLocale();

  // A manually edited or older binding can be refused before the window mounts.
  useEffect(() => {
    setSavedError("");
    if (!hotkey || validated.current === hotkey) return;
    const combo = canonicalHotkeyCombo(hotkey);
    if (combo === canonicalHotkeyCombo(defaultHotkey(true)) || combo === canonicalHotkeyCombo(defaultHotkey(false))) return;
    let disposed = false;
    void invoke("validate_hotkey", { hotkey }).catch((e: Error) => {
      if (!disposed) setSavedError(e.message);
    });
    return () => { disposed = true; };
  }, [hotkey, locale]);

  const mouseGesture = useRef<AbortController | null>(null);
  const capture = useRef<AbortController | null>(null);
  useEffect(() => () => {
    mouseGesture.current?.abort();
    capture.current?.abort();
  }, []);

  function cancelRecording() {
    capture.current?.abort();
    pressedRef.current = new Set();
    pendingRightModRef.current = null;
    setPressedKeys(new Set());
    setRecording(false);
  }

  async function commit(combo: string) {
    if (savingRef.current) return;
    setError(null);
    if (!combo) return;
    // Update the text input immediately so the user sees what we caught.
    setValue(combo);
    cancelRecording();
    savingRef.current = true;
    setSaving(true);
    try {
      await invoke("validate_hotkey", { hotkey: combo });
      const warning = assignmentWarning(combo, recordingMode === "push_to_talk");
      if (warning && !await confirmAction(warning, { label: t("Назначить") })) return;
      validated.current = combo;
      // One backend transaction registers and persists the binding, restoring
      // the previous shortcut if saving fails. The caller displays save errors.
      const saved = await onConfigChanged({ hotkey: combo });
      if (!saved) return;
      setEditing(false);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      savingRef.current = false;
      setSaving(false);
      requestAnimationFrame(() => field.current?.focus());
    }
  }

  async function startRecording() {
    if (savingRef.current || capture.current) return;
    setError(null);
    const controller = new AbortController();
    capture.current = controller;
    const { signal } = controller;
    window.addEventListener("blur", cancelRecording, { signal });
    window.addEventListener("pagehide", cancelRecording, { signal });
    signal.addEventListener("abort", () => {
      capture.current = null;
      void invoke("set_hotkey_capture", { active: false }).catch((e: Error) => setError(e.message));
    }, { once: true });
    try {
      // A global grab can consume the chord before the webview receives it.
      if (!isMacOS()) {
        const stop = await on("captured-current-shortcut", () => {
          if (!signal.aborted) void commit(hotkey || fallback);
        });
        if (signal.aborted) return stop();
        signal.addEventListener("abort", stop, { once: true });
      }
      // Wait until the OS hooks pass the bound mouse button through to the webview.
      await invoke("set_hotkey_capture", { active: true });
      if (!signal.aborted) setRecording(true);
    } catch (e) {
      if (signal.aborted) return;
      controller.abort();
      setError(e instanceof Error ? e.message : String(e));
    }
  }

  // Global key listeners are only attached while `recording` is true. We rely
  // on the in-window capture (the Tauri webview only sees the focused window)
  // — a true global capture would require macOS Accessibility TCC and is out
  // of scope here.
  useEffect(() => {
    if (!recording) return;
    function hasNonModifier(s: Set<string>): boolean {
      for (const k of s) if (!isHotkeyModifier(k)) return true;
      return false;
    }
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        e.preventDefault();
        e.stopPropagation();
        cancelRecording();
        return;
      }
      const token = normalizeHotkeyKey(e);
      if (!token) return;
      // Suppress browser/shortcut interference (Cmd+Space → Spotlight, etc.)
      e.preventDefault();
      e.stopPropagation();
      // Ignore OS key auto-repeat: the combo is captured once, on the initial
      // press of the non-modifier key, using whatever modifiers are held.
      if (e.repeat) return;
      // On Windows AltGr keyboard layouts, pressing physical Right Alt emits
      // ControlLeft followed by AltRight with key === "AltGraph". Treat that
      // pair as a standalone Right Alt trigger instead of a ctrl+alt chord.
      const isAltGraph = nativeAllowed
        && e.code === "AltRight"
        && e.key === "AltGraph"
        && pressedRef.current.size === 1
        && pressedRef.current.has("ctrl");
      if (isAltGraph) {
        pressedRef.current.delete("ctrl");
      }
      const rightMod = nativeAllowed && pressedRef.current.size === 0
        ? standaloneRightModifierToken(e, isMacOS(), nativeAllowed)
        : null;
      pendingRightModRef.current = rightMod;
      // Add the newly pressed key first so sequential modifier presses keep
      // their exact order; event modifier flags only fill in keys that were
      // already held before capture started.
      pressedRef.current.add(token);
      if (e.ctrlKey && !isAltGraph) pressedRef.current.add("ctrl");
      if (e.altKey) pressedRef.current.add("alt");
      if (e.shiftKey) pressedRef.current.add("shift");
      if (e.metaKey) pressedRef.current.add("cmd");
      if (pressedRef.current.size > 1) pendingRightModRef.current = null;
      setPressedKeys(new Set(pendingRightModRef.current ? [pendingRightModRef.current] : pressedRef.current));
      // A non-modifier is the "main" key — snapshot the current chord and
      // commit immediately. This avoids races between an idle timer and
      // keyup-driven mutations that caused combos to capture unreliably.
      if (hasNonModifier(pressedRef.current)) {
        const combo = formatHotkeyCombo(pressedRef.current);
        pressedRef.current = new Set();
        pendingRightModRef.current = null;
        setRecording(false);
        void commit(combo);
      }
    }
    function onKeyUp(e: KeyboardEvent) {
      const pendingRight = pendingRightModRef.current;
      if (pendingRight && standaloneRightModifierToken(e, isMacOS(), nativeAllowed) === pendingRight && pressedRef.current.size <= 1) {
        e.preventDefault();
        e.stopPropagation();
        pressedRef.current = new Set();
        pendingRightModRef.current = null;
        setRecording(false);
        void commit(pendingRight);
        return;
      }
      const token = normalizeHotkeyKey(e);
      if (!token) return;
      // Don't stopPropagation on keyup — let release events through.
      if (pressedRef.current.has(token)) {
        pressedRef.current.delete(token);
        setPressedKeys(new Set(pressedRef.current));
      }
    }
    function onMouseDown(e: MouseEvent) {
      const trigger = mouseTriggerToken(e.button, nativeAllowed);
      if (!trigger) return;
      e.preventDefault();
      e.stopPropagation();
      pressedRef.current = new Set();
      pendingRightModRef.current = null;
      // The confirmation dialog can unmount the recording listeners before release.
      mouseGesture.current?.abort();
      const gesture = new AbortController();
      mouseGesture.current = gesture;
      const options = { capture: true, signal: gesture.signal };
      const finish = () => gesture.abort();
      function suppress(event: MouseEvent) {
        if (event.button !== e.button) return;
        event.preventDefault();
        event.stopPropagation();
        if (event.type === "auxclick") finish();
      }
      window.addEventListener("mouseup", suppress, options);
      window.addEventListener("auxclick", suppress, options);
      window.addEventListener("mousedown", finish, options);
      window.addEventListener("blur", finish, { signal: gesture.signal });
      void commit(trigger);
    }
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("mousedown", onMouseDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("mousedown", onMouseDown, true);
    };
    // Capture only while armed; the synchronous saving ref also rejects a
    // second chord before React has removed these listeners.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recording, nativeAllowed]);

  if (editing) {
    return (
      <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        <div className="hotkey-edit" style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
          <input
            className="field mono"
            ref={field}
            data-testid="hotkey-input"
            aria-label={t("Горячая клавиша")}
            value={value}
            onChange={(e) => { setError(null); setValue(e.target.value); }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                // Do not let the same Enter activate the dialog's focused Cancel button.
                e.preventDefault();
                if (!e.repeat) void commit(value);
              }
              if (!savingRef.current && e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) { cancelRecording(); setEditing(false); }
            }}
            autoFocus
            disabled={recording || saving}
            placeholder={recording ? t("Нажмите комбинацию…") : undefined}
            style={{ height: "var(--control-h)", maxWidth: 260 }}
          />
          {!recording && (
            <>
              <button className="btn btn--primary" type="button" disabled={saving} onClick={() => void commit(value)}>
                <Icon name="check" size={12}/>{t("Применить")} </button>
              <button className="btn btn--ghost" type="button" disabled={saving} onClick={startRecording} aria-pressed={recording}>
                <Icon name="key" size={12}/>{t("Записать")} </button>
              <button className="btn btn--ghost" type="button" disabled={saving} onClick={() => { cancelRecording(); setEditing(false); }}>{t("Отмена")}</button>
            </>
          )}
          {recording && (
            <button className="btn btn--ghost hotkey-cancel-btn" type="button" onClick={cancelRecording} aria-label={t("Отменить запись")}>
               {t("Esc — отмена")} </button>
          )}
        </div>
        {recording && (
          <div className="hotkey-record-chip" role="status" aria-live="polite">
            <span className="hotkey-record-chip__hint">
              {nativeAllowed
                ? t("Нажмите комбинацию, правый модификатор или кнопку мыши")
                : t("Нажмите комбинацию…")}
            </span>
            <span className="hotkey-record-chip__keys">
              {pressedKeys.size === 0 ? (
                <span className="kbd hotkey-record-chip__placeholder">…</span>
              ) : (
                (() => {
                  const combo = formatHotkeyCombo(pressedKeys);
                  const parts = hotkeyParts(combo);
                  return parts.map((part, i, arr) => (
                    <span key={`${part}-${i}`} className="hotkey-record-chip__key" style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                      <span className="kbd">{part}</span>
                      {i < arr.length - 1 && <span style={{ color: "var(--ink-mute)" }}>+</span>}
                    </span>
                  ));
                })()
              )}
            </span>
          </div>
        )}
        {error && <div role="alert" style={{ color: "var(--err)", font: "500 11px/1.4 var(--font-sans)" }}>{error}</div>}
      </div>
    );
  }

  const shown = hotkey || fallback;
  return (
    <>
      <div className="hotkey-display">
        <div className="hotkey-display__keys">
          {linuxInput?.shortcut ? <span className="kbd">{linuxInput.shortcut}</span> : hotkeyParts(shown).map((key, i, arr) => <span key={`${key}-${i}`} style={{ display: "inline-flex", alignItems: "center", gap: 6 }}><span className="kbd">{key}</span>{i < arr.length - 1 && <span style={{ color: "var(--ink-mute)" }}>+</span>}</span>)}
        </div>
        <Hint text={t("Изменить")}>
          <button
            className="btn btn--ghost hotkey-display__edit"
            type="button"
            aria-label={t("Изменить")}
            onClick={() => { setError(savedError || null); setValue(shown); setEditing(true); }}
          ><Icon name="pencil" size={13}/></button>
        </Hint>
      </div>
      {linuxInput?.shortcut_failed && (
        <div className="hotkey-display__note" role="alert">
          {linuxInput.wayland
            ? t("Wayland не назначил сочетание. В системных настройках можно привязать Sotto --toggle-dictation.")
            : t("Не удалось назначить сочетание. Выберите другое или повторите попытку.")}
          <button type="button" className="btn btn--ghost" disabled={saving} onClick={() => void commit(shown)}>{t("Повторить")}</button>
        </div>
      )}
      {savedError && <p className="hotkey-display__note" style={{ color: "var(--err)" }} role="alert">{savedError}</p>}
      {import.meta.env.TAURI_ENV_PLATFORM === "windows" && dependsOnNumLock(shown) && (
        <p className="hotkey-display__note">{t("Срабатывает при включённом NumLock")}</p>
      )}
      {isMacOS() && isNativeTrigger(shown) && (
        <p className="hotkey-display__note">{t("Требует разрешения в «Универсальном доступе» macOS")}</p>
      )}
    </>
  );
}

export function RecordingModeSegmented({ value, hotkey, onConfigChanged }: { value: string; hotkey?: string; onConfigChanged: ConfigChanged }) {
  const normalized = value === "push_to_talk" ? "push_to_talk" : "toggle";
  return (
    <div className="capture-row__recording-mode">
      <Segmented
        value={normalized}
        options={[
          { value: "toggle", label: t("Переключать"), icon: "refresh" },
          { value: "push_to_talk", label: t("Удерживать"), icon: "mic" },
        ]}
        onChange={async (next) => {
          if (next === normalized) return;
          const warning = next === "push_to_talk" && hotkey && holdWarning(hotkey);
          if (warning && !await confirmAction(warning, { label: t("Включить удержание") })) return;
          await onConfigChanged({ recording_mode: next as "toggle" | "push_to_talk" });
        }}
      />
    </div>
  );
}
