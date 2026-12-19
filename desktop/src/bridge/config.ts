import { invoke } from "./invoke";
import type { ConfigChange, ConfigPatch, ConfigResult } from "./types";

export type ReplacementBaseline = [
  ConfigResult["replacement_rules"] | null,
  ConfigResult["replacements"] | null,
];

export type TelemetryDecision = {
  source: "first_dictation" | "settings";
  ui_language: import("../i18n").Locale;
};

export type SaveConfigChange = (
  change: ConfigChange,
  onError?: (message: string) => void,
  replacementBaseline?: ReplacementBaseline,
  telemetryDecision?: TelemetryDecision,
) => Promise<ConfigResult | null>;

export const STALE_REPLACEMENT_RULES = "stale_replacement_rules";

export function saveConfig(patch: ConfigPatch, replacementBaseline?: ReplacementBaseline, telemetryDecision?: TelemetryDecision): Promise<ConfigResult> {
  return invoke("save_config", {
    patch,
    ...(replacementBaseline && { replacementBaseline }),
    ...(telemetryDecision && { telemetryDecision }),
  });
}
