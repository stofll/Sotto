import type { ConfigResult, LinuxInput, RuntimeStatusResult } from "../bridge/types";
import { hotkeyParts } from "../hotkey";
import { t } from "../i18n";

// Wayland treats the configured shortcut as a preference. Its returned
// description is already formatted and can name a different combination.
export function shortcutDisplay(preferred?: string | null, input?: LinuxInput) {
  const shortcutNotice = input?.shortcut_failed
    ? input.wayland
      ? t("Wayland не назначил сочетание. Выберите другое или назначьте его в системных настройках для Sotto --toggle-dictation.")
      : t("Не удалось назначить сочетание. Выберите другое или повторите попытку.")
    : input?.wayland && !input.shortcut ? t("Подтвердите сочетание в системном диалоге.") : null;
  const keys = shortcutNotice ? [] : input?.shortcut ? [input.shortcut] : hotkeyParts(preferred ?? undefined);
  return { keys, shortcutNotice };
}

export function dictationControls(config: ConfigResult | null, input?: LinuxInput) {
  const { keys, shortcutNotice } = shortcutDisplay(config?.hotkey, input);
  const grantRequired = config?.auto_paste !== false && !!input?.wayland && !input.paste_granted;
  const manual = config?.auto_paste === false || grantRequired;
  const deliveryHint = !manual ? null : config?.preserve_clipboard
    ? t("Откройте «Историю» и скопируйте текст оттуда.")
    : t("Текст попадёт в буфер обмена. Вставьте его вручную.");
  const grantHint = grantRequired ? t("Для автовставки нажмите «Разрешить» под пунктом «Авто-вставка текста» в настройках.") : null;
  const manualHint = [deliveryHint, grantHint].filter(Boolean).join(" ");
  return { keys, shortcutNotice, manualHint, grantRequired };
}

/**
 * Runtime is authoritative for what can be claimed as loaded. The persisted
 * config may intentionally keep the previous selection after a failed switch.
 */
export function actualModelLabel(
  runtime: Pick<RuntimeStatusResult, "loaded_model" | "active_model"> | null | undefined,
  fallback: string,
): string {
  // New runtime snapshots always include `active_model`, including null in
  // an invalid/unconfigured cloud setup. Do not fall back to a stale local
  // engine in that case. Older snapshots without the field remain supported.
  const hasEffectiveRoute = !!runtime && "active_model" in runtime;
  const loaded = (hasEffectiveRoute ? runtime?.active_model : runtime?.loaded_model)?.trim();
  return loaded || fallback;
}
