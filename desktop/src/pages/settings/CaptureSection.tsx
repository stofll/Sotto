import { useEffect, useRef, useState } from "react";
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { Segmented } from "../../components/Shell";
import { Icon } from "../../components/Icon";
import { Hint } from "../../components/Hint";
import { t } from "../../i18n";
import {
  canonicalHotkeyCombo,
  DEFAULT_HOTKEY,
  dependsOnNumLock,
  formatHotkeyCombo,
  hotkeyParts,
  isHotkeyModifier,
  isMacOS,
  isNativeTrigger,
  mouseTriggerToken,
  normalizeHotkeyKey,
  standaloneRightModifierToken,
  supportsNativeTriggers,
} from "../../hotkey";
import type { ConfigChanged } from "./controls";

function hotkeyLabel(hotkey: string | undefined, fallback: string) {
  return hotkeyParts(hotkey || fallback);
}

export function HotkeyDisplay({ hotkey, fallback = DEFAULT_HOTKEY, onConfigChanged }: {
  hotkey?: string;
  fallback?: string;
  onConfigChanged: ConfigChanged;
}) {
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

  // Reject macOS shortcuts needed to leave or hide the app before calling
  // the native `validate_hotkey` command.
  const RESERVED = new Set([
    "cmd+q",
    "cmd+w",
    "cmd+h",
    "cmd+m",
    "cmd+space",
    "ctrl+cmd+q",
  ]);

  function cancelRecording() {
    pressedRef.current = new Set();
    pendingRightModRef.current = null;
    setPressedKeys(new Set());
    setRecording(false);
  }

  async function commit(combo: string) {
    if (savingRef.current) return;
    setError(null);
    if (!combo) return;
    if (RESERVED.has(canonicalHotkeyCombo(combo))) {
      const pretty = combo.split("+").join(" + ");
      setError(t("Комбинация {p0} зарезервирована системой. Выберите другую.", { p0: pretty }));
      cancelRecording();
      return;
    }
    // Update the text input immediately so the user sees what we caught.
    setValue(combo);
    cancelRecording();
    savingRef.current = true;
    setSaving(true);
    try {
      await tauriInvoke("validate_hotkey", { hotkey: combo });
      // One backend transaction registers and persists the binding, restoring
      // the previous shortcut if saving fails. The caller displays save errors.
      const saved = await onConfigChanged({ hotkey: combo });
      if (!saved) return;
      setEditing(false);
    } catch (e) {
      setError(String(e));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }

  function startRecording() {
    if (savingRef.current) return;
    setError(null);
    pressedRef.current = new Set();
    setPressedKeys(new Set());
    setRecording(true);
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
      const nativeAllowed = supportsNativeTriggers();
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
        ? standaloneRightModifierToken(e)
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
      setPressedKeys(new Set(pressedRef.current));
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
      if (pendingRight && standaloneRightModifierToken(e) === pendingRight && pressedRef.current.size <= 1) {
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
      const trigger = mouseTriggerToken(e.button);
      if (!trigger) return;
      e.preventDefault();
      e.stopPropagation();
      pressedRef.current = new Set();
      pendingRightModRef.current = null;
      setRecording(false);
      void commit(trigger);
    }
    function onAuxClick(e: MouseEvent) {
      if (mouseTriggerToken(e.button)) {
        e.preventDefault();
        e.stopPropagation();
      }
    }
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("auxclick", onAuxClick, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("mousedown", onMouseDown, true);
      window.removeEventListener("auxclick", onAuxClick, true);
    };
    // Capture only while armed; the synchronous saving ref also rejects a
    // second chord before React has removed these listeners.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recording]);

  if (editing) {
    return (
      <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        <div className="hotkey-edit" style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
          <input
            className="field mono"
            data-testid="hotkey-input"
            aria-label={t("Горячая клавиша")}
            value={value}
            onChange={(e) => setValue(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void commit(value);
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
              <button className="btn btn--ghost" type="button" disabled={saving} onClick={() => setEditing(false)}>{t("Отмена")}</button>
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
              {supportsNativeTriggers()
                ? t("Нажмите комбинацию, правый модификатор или кнопку мыши")
                : t("Нажмите комбинацию…")}
            </span>
            <span className="hotkey-record-chip__keys">
              {pressedKeys.size === 0 ? (
                <span className="kbd hotkey-record-chip__placeholder">…</span>
              ) : (
                (() => {
                  const combo = formatHotkeyCombo(pressedKeys);
                  const parts = combo.split("+");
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
        {error && <div style={{ color: "var(--err)", font: "500 11px/1.4 var(--font-sans)" }}>{error}</div>}
      </div>
    );
  }

  const shown = hotkey || fallback;
  return (
    <>
      <div className="hotkey-display">
        <div className="hotkey-display__keys">
          {hotkeyLabel(shown, fallback).map((key, i, arr) => <span key={`${key}-${i}`} style={{ display: "inline-flex", alignItems: "center", gap: 6 }}><span className="kbd">{key}</span>{i < arr.length - 1 && <span style={{ color: "var(--ink-mute)" }}>+</span>}</span>)}
        </div>
        <Hint text={t("Изменить")}>
          <button
            className="btn btn--ghost hotkey-display__edit"
            type="button"
            aria-label={t("Изменить")}
            onClick={() => { setValue(shown); setEditing(true); }}
          ><Icon name="pencil" size={13}/></button>
        </Hint>
      </div>
      {import.meta.env.TAURI_ENV_PLATFORM === "windows" && dependsOnNumLock(shown) && (
        <p className="hotkey-display__note">{t("Срабатывает при включённом NumLock")}</p>
      )}
      {isMacOS() && isNativeTrigger(shown) && (
        <p className="hotkey-display__note">{t("Требует разрешения в «Универсальном доступе» macOS")}</p>
      )}
    </>
  );
}

export function RecordingModeSegmented({ value, onConfigChanged }: { value: string; onConfigChanged: ConfigChanged }) {
  const normalized = value === "push_to_talk" ? "push_to_talk" : "toggle";
  return (
    <div className="capture-row__recording-mode">
      <Segmented
        value={normalized}
        options={[
          { value: "toggle", label: t("Переключать"), icon: "refresh" },
          { value: "push_to_talk", label: t("Удерживать"), icon: "mic" },
        ]}
        onChange={(next) => void onConfigChanged({ recording_mode: next as "toggle" | "push_to_talk" })}
      />
    </div>
  );
}
