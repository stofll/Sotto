// Keep every read-only hotkey surface aligned with the native fallback in
// `src-tauri/src/config.rs`. Persisted config still takes precedence.
export function isMacOS(): boolean {
  if (import.meta.env.TAURI_ENV_PLATFORM) {
    return import.meta.env.TAURI_ENV_PLATFORM === "darwin";
  }
  return typeof navigator !== "undefined" && /Mac/i.test(`${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`);
}

export function isLinux(): boolean {
  if (import.meta.env.TAURI_ENV_PLATFORM) {
    return import.meta.env.TAURI_ENV_PLATFORM === "linux";
  }
  return typeof navigator !== "undefined"
    && /Linux/i.test(`${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`)
    && !/Android/i.test(navigator.userAgent ?? "");
}

export function supportsNativeTriggers(linux = isLinux()): boolean {
  return !linux;
}

export function defaultHotkey(macos = isMacOS()): string {
  return macos ? "cmd+shift+space" : "ctrl+shift+space";
}

export const DEFAULT_HOTKEY = defaultHotkey();

const MODIFIERS = new Set(["ctrl", "alt", "shift", "cmd"]);
const CANONICAL_MOD_ORDER = ["ctrl", "alt", "shift", "cmd"];
const MOD_ALIASES: Record<string, string> = { control: "ctrl", super: "cmd", win: "cmd", meta: "cmd" };

export function isHotkeyModifier(token: string): boolean {
  return MODIFIERS.has(token);
}

/** Map a physical right-side modifier event to its standalone native trigger token. */
export function standaloneRightModifierToken(
  e: Pick<KeyboardEvent, "code">,
  macos = isMacOS(),
  nativeSupported = supportsNativeTriggers(),
): string | null {
  if (!nativeSupported) return null;
  if (e.code === "ControlRight") return "rctrl";
  if (e.code === "AltRight") return "ralt";
  if (macos && e.code === "MetaRight") return "rcmd";
  return null;
}

/** Map an extra mouse button (`mousedown.button`) to its native trigger token. */
export function mouseTriggerToken(button: number, nativeSupported = supportsNativeTriggers()): string | null {
  if (!nativeSupported) return null;
  if (button === 1) return "mousemiddle";
  if (button === 3) return "mouse4";
  if (button === 4) return "mouse5";
  return null;
}

const nativeTriggers = {
  rctrl: ["rctrl", "rightctrl", "rightcontrol", "controlright"],
  ralt: ["ralt", "rightalt", "roption", "rightoption", "altright"],
  rcmd: ["rcmd", "rightcmd", "rightcommand", "rightmeta", "rightsuper", "metaright"],
  mousemiddle: ["mousemiddle", "middleclick", "mouse3"],
  mouse4: ["mouse4", "mouseback", "xbutton1"],
  mouse5: ["mouse5", "mouseforward", "xbutton2"],
};

export function nativeTrigger(hotkey: string) {
  const token = hotkey.trim().toLowerCase();
  return (Object.keys(nativeTriggers) as Array<keyof typeof nativeTriggers>)
    .find((key) => nativeTriggers[key].includes(token));
}

export function isNativeTrigger(hotkey: string): boolean {
  return nativeTrigger(hotkey) !== undefined;
}

function splitCombo(keys: Iterable<string>, canonical: boolean): string {
  const mods: string[] = [];
  const nonMods: string[] = [];
  const seen = new Set<string>();
  for (const raw of keys) {
    const lower = raw.trim().toLowerCase();
    if (!lower) continue;
    const key = canonical ? (MOD_ALIASES[lower] ?? lower) : lower;
    if (seen.has(key)) continue;
    seen.add(key);
    (MODIFIERS.has(key) ? mods : nonMods).push(key);
  }
  if (canonical) mods.sort((a, b) => CANONICAL_MOD_ORDER.indexOf(a) - CANONICAL_MOD_ORDER.indexOf(b));
  return [...mods, ...nonMods].join("+");
}

/** Format pressed keys preserving the user's modifier press order while keeping
 *  the main (non-modifier) key last as required by `hotkey.rs::parse`. */
export function formatHotkeyCombo(keys: Iterable<string>): string {
  return splitCombo(keys, false);
}

/** Order- and alias-independent form used for reserved-shortcut checks. */
export function canonicalHotkeyCombo(combo: string): string {
  return splitCombo(combo.split("+"), true);
}

/** Key caps for showing a shortcut to the user. */
export function hotkeyParts(hotkey?: string, macos = isMacOS()): string[] {
  const superLabel = macos ? "Cmd" : "Win";
  const rightAltLabel = macos ? "Right Option" : "Right Alt";
  const labels: Record<string, string> = {
    ctrl: "Ctrl", control: "Ctrl", shift: "Shift", alt: "Alt",
    win: "Win", cmd: superLabel, super: superLabel,
    rctrl: "Right Ctrl", ralt: rightAltLabel, rcmd: "Right Cmd",
    mousemiddle: "Mouse Middle", mouse4: "Mouse 4", mouse5: "Mouse 5",
    space: "Space", enter: "Enter", esc: "Esc", tab: "Tab",
  };
  const trigger = hotkey && nativeTrigger(hotkey);
  if (trigger) return [labels[trigger]];
  return (hotkey || defaultHotkey(macos)).split("+").map((part) => labels[part.trim().toLowerCase()] ?? part.trim().toUpperCase()).filter(Boolean);
}

// Windows reports these as navigation keys (Insert, End, …) while Num Lock is
// off, so the shortcut only fires with Num Lock on.
export function dependsOnNumLock(hotkey: string): boolean {
  const key = hotkey.split("+").pop()?.trim().toLowerCase() ?? "";
  return /^numpad([0-9]|decimal)$/.test(key);
}

export function normalizeHotkeyKey(e: Pick<KeyboardEvent, "key" | "code">): string | null {
  // Modifier keys come through with both e.key and e.code reflecting the name.
  if (e.key === "Control" || e.code === "ControlLeft" || e.code === "ControlRight") return "ctrl";
  if (e.key === "Meta" || e.code === "MetaLeft" || e.code === "MetaRight") return "cmd";
  if (e.key === "Alt" || e.code === "AltLeft" || e.code === "AltRight") return "alt";
  if (e.key === "Shift" || e.code === "ShiftLeft" || e.code === "ShiftRight") return "shift";
  const named: Record<string, string> = {
    Space: "space", Escape: "escape", Enter: "enter", Tab: "tab",
    Backspace: "backspace", Delete: "delete",
    ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down",
    Home: "home", End: "end", PageUp: "pageup", PageDown: "pagedown",
  };
  if (named[e.code]) return named[e.code];
  if (/^F([1-9]|1\d|2[0-4])$/.test(e.code)) return e.code.toLowerCase();
  // Physical codes stay the same with Russian layouts and Shift pressed.
  if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3).toLowerCase();
  if (/^Digit[0-9]$/.test(e.code)) return e.code.slice(5);
  if (/^(Numpad[0-9]|NumpadAdd|NumpadSubtract|NumpadMultiply|NumpadDivide|NumpadDecimal|NumpadEnter|Minus|Equal|BracketLeft|BracketRight|Backslash|Semicolon|Quote|Backquote|Comma|Period|Slash|Insert)$/.test(e.code)) return e.code.toLowerCase();
  if (named[e.key]) return named[e.key];
  return null;
}
