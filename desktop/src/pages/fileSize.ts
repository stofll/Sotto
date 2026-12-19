import { formatDecimal, t } from "../i18n";

// Logs and recordings range from kilobytes to gigabytes. "0.0 MB" on a fresh
// install reports nothing, so small values are shown in kilobytes.
export function formatFileSize(bytes: number) {
  return bytes < 1024 * 1024
    ? t("{p0} КБ", { p0: Math.round(bytes / 1024).toString() })
    : formatMb(bytes);
}

export function formatMb(bytes: number) {
  return t("{p0} МБ", { p0: formatDecimal(bytes / 1024 ** 2, 1) });
}
