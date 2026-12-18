import { invoke } from "./invoke";

export type HistoryCopyVariant = "final" | "raw" | "formatted" | "rejected" | "bulk";

export type UiTelemetryEvent =
  | { type: "telemetry_notice_shown" | "telemetry_notice_dismissed" | "telemetry_details_opened" }
  | { type: "onboarding_step_viewed"; step: number; is_replay: boolean }
  | {
      type: "onboarding_completed";
      selected_model: string | null;
      enabled_presets: string[];
      download_started: boolean;
      is_replay: boolean;
    }
  | { type: "onboarding_skipped"; step: number; is_replay: boolean }
  | { type: "history_copied"; variant: HistoryCopyVariant };

/** Best-effort typed UI telemetry. Never throws or blocks user actions. */
export function trackUiEvent(event: UiTelemetryEvent): void {
  void invoke("track_ui_event", { event }).catch(() => {});
}
