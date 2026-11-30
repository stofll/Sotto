import { invoke } from "./invoke";
import type { ConfigChange, ConfigPatch, ConfigResult } from "./types";

export type ReplacementBaseline = [
  ConfigResult["replacement_rules"] | null,
  ConfigResult["replacements"] | null,
];

export type SaveConfigChange = (
  change: ConfigChange,
  onError?: (message: string) => void,
  replacementBaseline?: ReplacementBaseline,
) => Promise<ConfigResult | null>;

export const STALE_REPLACEMENT_RULES = "stale_replacement_rules";

export function saveConfig(patch: ConfigPatch, replacementBaseline?: ReplacementBaseline): Promise<ConfigResult> {
  return invoke("save_config", replacementBaseline ? { patch, replacementBaseline } : { patch });
}
