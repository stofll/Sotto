import { describe, expect, it } from "vitest";
import {
  canonicalHotkeyCombo,
  defaultHotkey,
  dependsOnNumLock,
  formatHotkeyCombo,
  hotkeyParts,
  isNativeTrigger,
  mouseTriggerToken,
  normalizeHotkeyKey,
  standaloneRightModifierToken,
  supportsNativeTriggers,
} from "./hotkey";

describe("physical hotkey capture", () => {
  it.each([
    ["@", "Digit2", "2"], ["ц", "KeyW", "w"], ["W", "KeyW", "w"],
    ["+", "Equal", "equal"], ["F12", "F12", "f12"],
    ["2", "Numpad2", "numpad2"], ["ArrowDown", "Numpad2", "numpad2"], ["Enter", "NumpadEnter", "numpadenter"], ["Escape", "Escape", "escape"],
    ["ArrowLeft", "ArrowLeft", "left"], ["Unidentified", "", null],
  ])("maps %s / %s to %s", (key, code, expected) => {
    expect(normalizeHotkeyKey({ key, code })).toBe(expected);
  });

  it.each([
    ...Array.from({ length: 26 }, (_, i) => String.fromCharCode(65 + i)).map((c) => [`Key${c}`, c.toLowerCase()]),
    ...Array.from({ length: 10 }, (_, i) => [`Digit${i}`, `${i}`]),
    ...Array.from({ length: 24 }, (_, i) => [`F${i + 1}`, `f${i + 1}`]),
    ...Array.from({ length: 10 }, (_, i) => [`Numpad${i}`, `numpad${i}`]),
    ["NumpadAdd", "numpadadd"], ["NumpadSubtract", "numpadsubtract"], ["NumpadMultiply", "numpadmultiply"],
    ["NumpadDivide", "numpaddivide"], ["NumpadDecimal", "numpaddecimal"], ["NumpadEnter", "numpadenter"],
    ["Space", "space"], ["Enter", "enter"], ["Tab", "tab"], ["Backspace", "backspace"],
    ["Delete", "delete"], ["Insert", "insert"], ["ArrowRight", "right"], ["ArrowUp", "up"],
    ["Home", "home"], ["End", "end"], ["PageUp", "pageup"], ["PageDown", "pagedown"],
    ["Minus", "minus"], ["BracketLeft", "bracketleft"], ["BracketRight", "bracketright"], ["Backslash", "backslash"],
    ["Semicolon", "semicolon"], ["Quote", "quote"], ["Backquote", "backquote"], ["Comma", "comma"],
    ["Period", "period"], ["Slash", "slash"],
  ])("maps physical code %s to %s regardless of layout", (code, expected) => {
    // With NumLock off or a Russian layout, `key` differs from the key's label.
    expect(normalizeHotkeyKey({ key: "Unidentified", code })).toBe(expected);
  });

  it.each([
    ["Control", "ControlLeft", "ctrl"], ["Control", "ControlRight", "ctrl"],
    ["Alt", "AltLeft", "alt"], ["AltGraph", "AltRight", "alt"],
    ["Shift", "ShiftLeft", "shift"], ["Shift", "ShiftRight", "shift"],
    ["Meta", "MetaLeft", "cmd"], ["Meta", "MetaRight", "cmd"],
  ])("maps modifier %s / %s to %s", (key, code, expected) => {
    expect(normalizeHotkeyKey({ key, code })).toBe(expected);
  });

  it.each([
    ["CapsLock", "CapsLock"], ["NumLock", "NumLock"], ["ContextMenu", "ContextMenu"],
    ["Unidentified", "IntlBackslash"], ["Unidentified", "F25"],
  ])("ignores unsupported key %s / %s", (key, code) => {
    expect(normalizeHotkeyKey({ key, code })).toBeNull();
  });
});

describe("Num Lock dependency", () => {
  it.each([
    ["numpad0", true], ["numpad9", true], ["alt+numpad7", true], ["Ctrl + NumpadDecimal", true],
    ["numpadadd", false], ["numpaddivide", false], ["numpadenter", false],
    ["ctrl+0", false], ["f5", false], ["numpad0+ctrl", false], ["", false],
  ])("%s depends on Num Lock: %s", (hotkey, expected) => {
    expect(dependsOnNumLock(hotkey)).toBe(expected);
  });
});

describe("hotkey formatting and platform defaults", () => {
  it("offers native modifier and mouse triggers only outside Linux", () => {
    expect(supportsNativeTriggers(true)).toBe(false);
    expect(supportsNativeTriggers(false)).toBe(true);
  });

  it("uses Command on macOS and Control elsewhere by default", () => {
    expect(defaultHotkey(true)).toBe("cmd+shift+space");
    expect(defaultHotkey(false)).toBe("ctrl+shift+space");
    expect(hotkeyParts(undefined, true)).toEqual(["Cmd", "Shift", "Space"]);
    expect(hotkeyParts(undefined, false)).toEqual(["Ctrl", "Shift", "Space"]);
    expect(hotkeyParts("cmd+shift+k", true)).toEqual(["Cmd", "Shift", "K"]);
    expect(hotkeyParts("cmd+shift+k", false)).toEqual(["Win", "Shift", "K"]);
  });

  it("preserves exact modifier press order while keeping the main key last", () => {
    expect(formatHotkeyCombo(["cmd", "shift", "space"])).toBe("cmd+shift+space");
    expect(formatHotkeyCombo(["shift", "cmd", "space"])).toBe("shift+cmd+space");
    expect(formatHotkeyCombo(["alt", "ctrl", "shift", "k"])).toBe("alt+ctrl+shift+k");
    expect(formatHotkeyCombo(["space", "cmd", "shift"])).toBe("cmd+shift+space");
  });

  it("canonicalizes order and aliases for reserved-shortcut checks", () => {
    expect(canonicalHotkeyCombo("cmd+ctrl+q")).toBe("ctrl+cmd+q");
    expect(canonicalHotkeyCombo("Control + Super + Q")).toBe("ctrl+cmd+q");
    expect(canonicalHotkeyCombo("shift+cmd+space")).toBe("shift+cmd+space");
    expect(canonicalHotkeyCombo("cmd+shift+space")).toBe("shift+cmd+space");
  });

  it("maps standalone right modifiers and extra mouse buttons with platform labels", () => {
    expect(standaloneRightModifierToken({ code: "ControlRight" }, false, true)).toBe("rctrl");
    expect(standaloneRightModifierToken({ code: "AltRight" }, false, true)).toBe("ralt");
    expect(standaloneRightModifierToken({ code: "MetaRight" }, false, true)).toBeNull();
    expect(standaloneRightModifierToken({ code: "MetaRight" }, true, true)).toBe("rcmd");
    expect(standaloneRightModifierToken({ code: "ControlLeft" }, false, true)).toBeNull();
    expect(standaloneRightModifierToken({ code: "ShiftRight" }, true, true)).toBeNull();
    // Disabled on Wayland (nativeSupported = false)
    expect(standaloneRightModifierToken({ code: "ControlRight" }, false, false)).toBeNull();
    expect(standaloneRightModifierToken({ code: "AltRight" }, false, false)).toBeNull();

    expect(mouseTriggerToken(0, true)).toBeNull();
    expect(mouseTriggerToken(2, true)).toBeNull();
    expect(mouseTriggerToken(1, true)).toBe("mousemiddle");
    expect(mouseTriggerToken(3, true)).toBe("mouse4");
    expect(mouseTriggerToken(4, true)).toBe("mouse5");
    expect(mouseTriggerToken(3, false)).toBeNull();

    expect(isNativeTrigger("rctrl")).toBe(true);
    expect(isNativeTrigger("mouse4")).toBe(true);
    expect(isNativeTrigger("ctrl+shift+space")).toBe(false);

    expect(hotkeyParts("rctrl", false)).toEqual(["Right Ctrl"]);
    expect(hotkeyParts("ralt", false)).toEqual(["Right Alt"]);
    expect(hotkeyParts("ralt", true)).toEqual(["Right Option"]);
    expect(hotkeyParts("rcmd", true)).toEqual(["Right Cmd"]);
    expect(hotkeyParts("mouse4", false)).toEqual(["Mouse 4"]);
    expect(hotkeyParts("mousemiddle", false)).toEqual(["Mouse Middle"]);
  });
});
