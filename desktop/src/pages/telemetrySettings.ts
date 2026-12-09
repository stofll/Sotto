/** Sending is on by default unless explicitly disabled (`false`). */
export function isTelemetryEnabled(value: boolean | undefined): boolean {
  return value !== false;
}

/** `true` or `false` in config means the user has already answered. */
export function hasTelemetryDecision(value: boolean | undefined): boolean {
  return typeof value === "boolean";
}

/** The main window notifies once after the first successful dictation when no
 *  explicit decision is stored yet, so the user sees what is collected and can
 *  opt out right away. */
export function shouldOfferTelemetryConsent(config: { telemetry_enabled?: boolean; onboarding_completed?: boolean } | null, transcriptions: number): boolean {
  return !!config && config.onboarding_completed !== false && !hasTelemetryDecision(config.telemetry_enabled) && transcriptions > 0;
}
