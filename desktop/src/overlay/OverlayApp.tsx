import { rustInvoke as tauriInvoke } from "../bridge/rustInvoke";
import { Hint } from "../components/Hint";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Icon } from "../components/Icon";
import { t, useLocale } from "../i18n";
import { overlayPalette } from "./overlayPalette";
import { deliveryLabel, overlayDetail, recordingClock } from "./overlayDetail";
import { OverlayWaveform } from "./OverlayWaveform";
import { isOverlayBody, useOverlaySession, type OverlaySession } from "./useOverlaySession";
import { regionOf, type Recipe, type ScenePhase } from "./overlayRecipe";
import { limitSecondsOf, usesCloudEngine } from "./recordingFigures";
import { useOverlayNotch } from "./useOverlayNotch";
import { usePasteTarget } from "./usePasteTarget";
import { recordingLimitMinutes } from "../pages/recordingLimitSettings";
import { audioLevelSource } from "./levelSource";
import type { SceneProps } from "./OverlayScene";

// The recipe scene is the constructor's overlay; configs without a recipe keep the forms below.
const OverlayScene = lazy(() => import("./OverlayScene")
  .then((m) => ({ default: m.OverlayScene }))
  .catch(() => ({ default: SceneFallback })));

// This stays in the entry chunk so a missing scene cannot take cancellation
// away. It fits even the smallest native window without needing scene CSS.
function SceneFallback({ phase, status, timer, close, loading = false }: Pick<SceneProps, "phase" | "status" | "timer" | "close"> & { loading?: boolean }) {
  return <div className="overlay-scene-fallback" role="status" aria-busy={loading}>
    <span>{phase === "recording" ? timer : status}</span>
    {phase !== "pasted" && <button className="overlay-close" aria-label={close.label}
      onClick={close.onClick} disabled={close.disabled}><Icon name="x" size={14}/></button>}
  </div>;
}

// A missing animation chunk must not unmount the recording/cancel controls.
const OverlayGlow = lazy(() => import("./OverlayGlow")
  .then((m) => ({ default: m.OverlayGlow }))
  .catch(() => ({ default: GlowFallback })));

function GlowFallback() {
  return <div className="overlay-glow" aria-hidden="true" />;
}

export function OverlayApp() {
  useLocale();
  const session = useOverlaySession();
  const surfaceRef = useRef<HTMLDivElement>(null);
  const { state, layout, previewText, streaming, handleClose, isClosing, config, preferences, hovered, setHovered } = session;
  if (state === null) return null;
  if (preferences.recipe) return <RecipeOverlay session={session} recipe={preferences.recipe}/>;
  const bead = layout === "bead";
  const glow = layout === "glow";
  // The limit countdown shows even with the timer turned off: it is the only
  // warning before the recording stops by itself.
  const timerOn = preferences.show_timer || session.limitAt !== null;
  const showTimer = timerOn && state === "recording";
  const closeLabel = finished(state) ? t("Закрыть") : t("Отменить запись");
  return (
    <div data-testid="overlay" data-state={state} data-layout={layout === "pill" ? "compact" : layout} data-size={preferences.size} data-timer={timerOn ? "on" : "off"} data-hovered={hovered ? "true" : "false"} data-leaving={session.leaving ? "true" : undefined} className="overlay" style={config ? overlayPalette(preferences) : undefined}>
      <div className="overlay-shell" onPointerEnter={() => setHovered(true)} onPointerLeave={() => setHovered(false)}>
        <div className="overlay-surface" ref={surfaceRef}>
          {glow ? <>
            <Suspense fallback={null}>
              <OverlayGlow key={session.dictationKey} mode={glowMode(state)} size={preferences.size} />
            </Suspense>
            <div className="overlay-composer-body">
              {state === "recording"
                ? streaming ? <PreviewPane text={previewText} /> : null
                : <StateDetail session={session} />}
            </div>
            <div className="overlay-composer-bar">
              {showTimer ? <TimerBadge session={session} /> : <span />}
              <button className="overlay-close" aria-label={closeLabel} onClick={handleClose} disabled={isClosing}>
                <Icon name="x" size={15} />
              </button>
            </div>
          </> : <>
            <div className="overlay-glow" aria-hidden="true" />
            <div className="overlay-row">
              {!bead && <div className="overlay-timer-slot">{showTimer && <TimerBadge session={session} />}</div>}
              <div className="overlay-detail">
                {state === "recording"
                  ? <OverlayWaveform key={session.dictationKey} surfaceRef={surfaceRef} circular={bead} />
                  : bead ? <span className="overlay-bead-status" aria-label={beadLabel(state, session.destination)} role="status" /> : <StateDetail session={session} />}
              </div>
              <button className="overlay-close" aria-label={closeLabel} onClick={handleClose} disabled={isClosing}>
                <Icon name="x" size={15} />
              </button>
            </div>
            {layout === "streaming" && <PreviewPane text={previewText} />}
          </>}
        </div>
      </div>
    </div>
  );
}

function scenePhase(state: NonNullable<OverlaySession["state"]>): ScenePhase {
  if (state === "recording" || state === "pasted" || state === "error") return state;
  // A designed scene has no buttons of its own: the note reads as a result.
  if (state === "late") return "pasted";
  return "processing";
}

function RecipeOverlay({ session, recipe }: { session: OverlaySession; recipe: Recipe }) {
  const { state, preferences, config } = session;
  const now = useNow(state === "recording" || state === "done");
  const surfaceRef = useRef<HTMLDivElement>(null);
  const entered = useEntered();
  const target = usePasteTarget(regionOf(recipe, "target") !== null, session.dictationKey);
  const notch = useOverlayNotch(recipe.shell === "notch");
  if (state === null) return null;
  const clock = recordingClock(session.recordingStartedAt, session.recordingStoppedAt, session.limitAt, now);
  const detail = overlayDetail({
    state, pastedLength: session.pastedLength, destination: session.destination,
    polishingMs: session.decodedAt === null ? 0 : now - session.decodedAt,
    errorText: session.errorText, aiProblem: session.aiProblem,
  });
  const status = detail.kind === "waveform" ? ""
    : detail.kind === "progress" ? (detail.seconds === undefined ? detail.label : `${detail.label} ${t("{p0} с", { p0: detail.seconds })}`)
    : "warning" in detail ? `${detail.text} · ${detail.warning}` : detail.text;
  const language = (config?.language || "auto").toUpperCase();
  return <div data-testid="overlay" data-state={state} data-layout="recipe" className="overlay" style={config ? overlayPalette(preferences) : undefined}
    onPointerMove={(event) => session.setHovered(isOverlayBody(event.target))} onPointerLeave={() => session.setHovered(false)}>
    <Suspense fallback={<SceneFallback loading phase={scenePhase(state)} timer={clock.text} status={status}
      close={{ label: finished(state) ? t("Закрыть") : t("Отменить запись"), text: t("Отмена"), onClick: session.handleClose, disabled: session.isClosing }}/>}>
      <OverlayScene key={session.dictationKey} recipe={recipe} size={preferences.size} phase={scenePhase(state)}
        streaming={session.streaming} notch={notch} needsText={session.needsText}
        draft={session.previewText} draftPlaceholder={t("Говорите — текст появится здесь")}
        timer={state === "loading" ? "--:--" : clock.text} limited={clock.limited} status={status}
        figures={{
          elapsed: clock.elapsed, limitSeconds: limitSecondsOf(recordingLimitMinutes(config?.recording_limit_minutes)),
          cloud: usesCloudEngine(config?.ai_processing?.pipeline_mode), target,
        }}
        mode={{ full: config?.model ? `${language} · ${config.model}` : language, short: language }}
        close={{
          label: finished(state) ? t("Закрыть") : t("Отменить запись"),
          text: finished(state) ? t("Закрыть") : t("Отмена"),
          onClick: session.handleClose, disabled: session.isClosing,
        }}
        hovered={session.hovered} surfaceRef={surfaceRef} source={audioLevelSource} shown={entered && !session.leaving} leaving={session.leaving}/>
    </Suspense>
  </div>;
}

/** Nothing left to cancel: the close button only dismisses the note. */
function finished(state: NonNullable<OverlaySession["state"]>) {
  return state === "pasted" || state === "error" || state === "late";
}

function glowMode(state: NonNullable<OverlaySession["state"]>): "listen" | "process" | "idle" {
  if (state === "recording") return "listen";
  if (state === "loading" || state === "processing" || state === "done") return "process";
  return "idle";
}

function beadLabel(state: NonNullable<OverlaySession["state"]>, destination: OverlaySession["destination"]) {
  if (state === "loading") return t("Подготавливаю локальную модель");
  if (state === "pasted") return deliveryLabel(destination, null);
  if (state === "late") return t("LLM ответила позже — результат в истории");
  return t("Обрабатываю");
}

/**
 * False for the first frame after mount, so the scene starts hidden and its
 * entrance transition runs. Rust shows the window about one frame after the
 * state event; the timeout covers a WebView that draws no frames while it is
 * still hidden.
 */
function useEntered() {
  const [entered, setEntered] = useState(false);
  useEffect(() => {
    const enter = () => setEntered(true);
    const frame = requestAnimationFrame(() => requestAnimationFrame(enter));
    const timer = window.setTimeout(enter, 60);
    return () => { cancelAnimationFrame(frame); window.clearTimeout(timer); };
  }, []);
  return entered;
}

function useNow(active: boolean) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 250);
    return () => window.clearInterval(timer);
  }, [active]);
  return now;
}

function TimerBadge({ session }: { session: OverlaySession }) {
  const now = useNow(session.state === "recording");
  const clock = recordingClock(session.recordingStartedAt, session.recordingStoppedAt, session.limitAt, now);
  const duration = session.state === "loading" ? "--:--" : clock.text;
  const badge = <div className="overlay-timer" data-limit={clock.limited ? "true" : undefined}><span className="overlay-dot" /><span>{duration}</span></div>;
  return clock.limited
    ? <Hint asChild text={t("Запись скоро остановится автоматически и будет распознана")}>{badge}</Hint>
    : badge;
}

function StateDetail({ session }: { session: OverlaySession }) {
  const now = useNow(session.state === "done");
  const detail = overlayDetail({
    state: session.state!, pastedLength: session.pastedLength, destination: session.destination,
    polishingMs: session.decodedAt === null ? 0 : now - session.decodedAt,
    errorText: session.errorText, aiProblem: session.aiProblem,
  });
  if (detail.kind === "waveform") return null;
  if (session.state === "late") return <LateAnswerNote session={session} text={detail.kind === "text" ? detail.text : ""}/>;
  if (detail.kind === "progress") {
    return <div className="overlay-progress"><span>{detail.label}</span>{detail.seconds !== undefined && <span className="overlay-counter">{t("{p0} с", { p0: detail.seconds })}</span>}</div>;
  }
  if ("warning" in detail) {
    return <div className="overlay-result"><div>{detail.text}</div><Hint asChild ifClipped text={detail.warning}><div>{detail.warning}</div></Hint></div>;
  }
  // Both lines are cut to the width of the overlay; the bubble is how the
  // rest of a long error is read, not a second copy of what already fits.
  return <Hint asChild ifClipped text={detail.text}><div className="overlay-text">{detail.text}</div></Hint>;
}

/** The note about a late LLM answer, with the two things worth doing about
 *  it. Both close the note: it has been acted on. */
function LateAnswerNote({ session, text }: { session: OverlaySession; text: string }) {
  const id = session.lateEntryId;
  const visibleEntry = useRef(id);
  useLayoutEffect(() => {
    visibleEntry.current = id;
    return () => { visibleEntry.current = null; };
  }, [id]);
  const done = (request: Promise<unknown>) => {
    // A history reply can arrive after this note has been replaced by a recording.
    void request.then(() => {
      if (id !== null && visibleEntry.current === id) session.handleClose();
    }).catch(() => {});
  };
  return <div className="overlay-late">
    <Hint asChild ifClipped text={text}><div className="overlay-text">{text}</div></Hint>
    <div className="overlay-late__actions">
      <button type="button" className="overlay-late__action" disabled={id === null}
        onClick={() => id !== null && done(tauriInvoke("copy_history_entry", { id }))}>{t("Копировать")}</button>
      <button type="button" className="overlay-late__action" disabled={id === null}
        onClick={() => id !== null && done(tauriInvoke("open_history_entry", { id }))}>{t("Открыть в истории")}</button>
    </div>
  </div>;
}

function PreviewPane({ text }: { text: string }) {
  const ref = useRef<HTMLDivElement>(null);
  // Hypotheses can rewrite earlier words; show their latest end before paint.
  useLayoutEffect(() => {
    const node = ref.current;
    if (node) node.scrollTop = node.scrollHeight;
  }, [text]);
  return <div ref={ref} className={`overlay-preview${text ? "" : " overlay-preview-empty"}`}>
    {text || t("Говорите — текст появится здесь")}
  </div>;
}
