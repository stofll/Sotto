import { Fragment, useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { ConfigChange, ConfigPatch, ConfigResult, MicrophoneResult, ModelInfo, RuntimeStatusResult, TextFormattingConfig } from "../bridge/types";
import { getDictionaryPresets } from "../bridge/dictionaries";
import { trackUiEvent } from "../bridge/telemetry";
import { Card, Switch, type DownloadProgress, type TabId } from "../components/Shell";
import { Icon } from "../components/Icon";
import { Hint } from "../components/Hint";
import { AccessibilityNotice } from "../components/AccessibilityNotice";
import { HotkeyDisplay, RecordingModeSegmented } from "../pages/settings/CaptureSection";
import { MicPicker } from "../pages/settings/MicrophoneSection";
import { UiLanguagePicker } from "../pages/settings/LanguageSection";
import { ModelActionOverlays, useModelActions } from "../pages/modelActions";
import { downloadSpaceText } from "../pages/modelAssessment";
import { useModelAssessments } from "../pages/useModelAssessments";
import { presetLabel } from "../pages/dictionarySets";
import { dictationControls } from "../pages/runtimePresentation";
import { speechLanguage, t, tPlural, useLocale } from "../i18n";
import { onboardingExitTab, onboardingModels, onboardingStep } from "./modelChoices";
import "./onboarding.css";

export type OnboardingProps = {
  active: boolean;
  isReplay?: boolean;
  toolbarTarget: HTMLDivElement | null;
  config: ConfigResult;
  models: ModelInfo[];
  modelsLoading: boolean;
  onRetryModels: () => void;
  microphones: MicrophoneResult[];
  microphonesLoading: boolean;
  runtime: RuntimeStatusResult | null;
  progress: DownloadProgress | null;
  onConfigChanged: (change: ConfigChange, onError?: (message: string) => void) => Promise<ConfigResult | null>;
  onRefreshModels: (finishedPreparation?: string) => Promise<void>;
  onNavigate: (tab: TabId) => void;
  onToggleTheme: () => void;
  /** Whether the post-introduction card is on screen; it stands in for the
   *  window's missing-model warning. */
  onCardShown?: (shown: boolean) => void;
  /** Nothing is left to show or finish: the window may unmount the introduction. */
  onEnd: () => void;
};

type PresetSummary = { id: string; count: number | null };

const BUILTIN_PRESET_IDS = ["development", "ai_voice", "work_apps"] as const;

const PRESET_SAMPLES: Record<string, string[]> = {
  development: ["Git", "Docker", "TypeScript"],
  ai_voice: ["Whisper", "Claude", "ChatGPT"],
  work_apps: ["Figma", "Slack", "Notion"],
};

const SPEECH_BARS = [
  { height: 8, opacity: 0.45, delay: "-0.15s", duration: "1.55s" },
  { height: 15, opacity: 0.65, delay: "-0.75s", duration: "1.85s" },
  { height: 22, opacity: 0.85, delay: "-0.35s", duration: "1.45s" },
  { height: 28, opacity: 1, delay: "-1.05s", duration: "1.7s" },
  { height: 24, opacity: 0.95, delay: "-0.55s", duration: "1.5s" },
  { height: 30, opacity: 1, delay: "-1.3s", duration: "1.9s" },
  { height: 21, opacity: 0.85, delay: "-0.25s", duration: "1.6s" },
  { height: 14, opacity: 0.65, delay: "-0.9s", duration: "1.75s" },
  { height: 8, opacity: 0.45, delay: "-0.45s", duration: "1.5s" },
];

function modelDescription(model: ModelInfo) {
  if (model.id === "gigaam-v4") return t("Русский и английский. Сама ставит знаки, текст приходит в конце фразы.");
  if (model.id === "nemotron-streaming") return t("Потоковая: слова появляются, пока вы говорите. Русский и английский.");
  if (model.id === "turbo") return t("Если языков много. Может распознавать на видеокарте.");
  return t("Модель, которой вы пользуетесь сейчас.");
}

function modelTags(model: ModelInfo): { label: string; accent?: boolean }[] {
  const tags: { label: string; accent?: boolean }[] = [];
  if (model.id === "gigaam-v4") {
    tags.push({ label: "RU · EN" }, { label: "CPU" });
  } else if (model.id === "nemotron-streaming") {
    tags.push({ label: t("Потоковая"), accent: true }, { label: "RU · EN" });
  } else if (model.id === "turbo") {
    tags.push({ label: t("Много языков") }, { label: "GPU / CPU" });
  }
  return tags;
}

function SelectionMark({ checked }: { checked: boolean }) {
  return <span className={`onboarding__check${checked ? " onboarding__check--on" : ""}`} aria-hidden="true">
    {checked && <Icon name="check" size={11}/>}
  </span>;
}

function ModelChoice({ model, selected, disabled, onChoose }: { model: ModelInfo; selected: boolean; disabled: boolean; onChoose: () => void }) {
  const id = useId();
  const tags = modelTags(model);
  return <Card pad="rows" className={`onboarding__model${selected ? " onboarding__model--selected" : ""}`}>
    <label>
      <input className="onboarding__radio" type="radio" name="onboarding-model" value={model.id} checked={selected} disabled={disabled} aria-labelledby={`${id}-name`} aria-describedby={`${id}-about`} onChange={onChoose}/>
      <div className="onboarding__choice-head">
        <h2 id={`${id}-name`}>{model.label}</h2>
        <SelectionMark checked={selected}/>
      </div>
      {tags.length > 0 && <div className="onboarding__tags">
        {tags.map((tag) => <span key={tag.label} className={`onboarding__tag${tag.accent ? " onboarding__tag--accent" : ""}`}>{tag.label}</span>)}
      </div>}
      <p id={`${id}-about`}>{modelDescription(model)}</p>
      <div className="onboarding__choice-foot">
        <span className="mono">{model.size}</span>
        {model.downloaded && <span className="tag">{t("Скачана")}</span>}
      </div>
    </label>
  </Card>;
}

/** Remains mounted after completion while its banner or a background download
 *  still has something to show, then ends the session through `onEnd`. */
export default function Onboarding(props: OnboardingProps) {
  const { active, isReplay = false, toolbarTarget, config, models, modelsLoading, onRetryModels, microphones, microphonesLoading, runtime, progress, onConfigChanged, onRefreshModels, onNavigate, onToggleTheme, onCardShown, onEnd } = props;
  const locale = useLocale();
  const step = onboardingStep(config.onboarding_step);
  const cloud = config.ai_processing?.pipeline_mode === "cloud";
  // A fresh installation has no speech language yet; the interface language is
  // the best guess of what the user will dictate.
  const choices = onboardingModels(models, config.language?.trim() || speechLanguage(locale), config.model);
  // The choice shows and counts at once; its write may still be queued when
  // the user presses the download button.
  const [picked, setPicked] = useState<string | null>(null);
  const chosen = choices.find((model) => model.id === (picked ?? config.onboarding_model ?? config.model)) ?? choices[0];
  const [presets, setPresets] = useState<PresetSummary[]>(() => BUILTIN_PRESET_IDS.map((id) => ({ id, count: null })));
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [banner, setBanner] = useState(false);
  const [moving, setMoving] = useState(() => document.hasFocus() && document.visibilityState !== "hidden");
  const saving = useRef(false);
  const trackedStep = useRef<string | null>(null);
  const startedDownload = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const bannerCopy = useRef<HTMLDivElement>(null);
  const assessments = useModelAssessments(models.map((model) => `${model.id}:${model.downloaded}`).join(","), active && step === 1);
  const actions = useModelActions({
    models, value: config.model, language: config.language, onRefreshModels, trackOwnDownloadsOnly: true,
    onConfigChanged: (patch) => onConfigChanged({
      ...patch,
      ...(cloud ? { ai_processing: { pipeline_mode: "local" } } : {}),
    }),
  });
  // A download started on the Models page counts too; that page activates it.
  const inFlight = actions.activeDownloads;
  const downloading = inFlight.length > 0;
  const idle = !active && !banner && !downloading && !actions.status;
  const enabledPresets = config.text_formatting?.enabled_presets ?? [];

  useEffect(() => { if (active) heading.current?.focus(); }, [active, step]);
  useEffect(() => {
    if (!active) {
      trackedStep.current = null;
      startedDownload.current = false;
      return;
    }
    const key = `${step}:${isReplay}`;
    if (trackedStep.current === key) return;
    trackedStep.current = key;
    trackUiEvent({ type: "onboarding_step_viewed", step, is_replay: isReplay });
  }, [active, step, isReplay]);
  useEffect(() => { if (!active && banner) bannerCopy.current?.focus(); }, [active, banner]);
  useEffect(() => { if (idle) onEnd(); }, [idle, onEnd]);
  useEffect(() => {
    onCardShown?.(!active && banner);
    return () => onCardShown?.(false);
  }, [active, banner, onCardShown]);
  useEffect(() => {
    if (!active || step !== 3) return;
    let cancelled = false;
    void getDictionaryPresets()
      .then((sets) => {
        if (!cancelled && Array.isArray(sets) && sets.length > 0) {
          setPresets(sets.map(([id, words]) => ({ id, count: words.length })));
        }
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [active, step]);
  useEffect(() => {
    if (!active) return;
    const pause = () => setMoving(false);
    const resume = () => setMoving(document.hasFocus() && document.visibilityState !== "hidden");
    document.addEventListener("visibilitychange", resume);
    window.addEventListener("blur", pause);
    window.addEventListener("focus", resume);
    return () => {
      document.removeEventListener("visibilitychange", resume);
      window.removeEventListener("blur", pause);
      window.removeEventListener("focus", resume);
    };
  }, [active]);

  async function save(patch: ConfigPatch) {
    if (saving.current) return null;
    saving.current = true;
    setBusy(true);
    setFailed(null);
    let reason = "";
    const result = await onConfigChanged(patch, (message) => { reason = message; });
    if (!result) setFailed(reason);
    saving.current = false;
    setBusy(false);
    return result;
  }

  async function finish(skipped: boolean) {
    // Shown before the write lands, so the finished flow never renders a frame
    // with neither the introduction nor its banner. The download and inactive
    // effects can run before this write settles, so read the state they clear
    // and the configuration the write returns after it resolves.
    setBanner(true);
    const downloadStarted = startedDownload.current || downloading;
    // Rust resolves the language under the config lock against the active route.
    const saved = await save({
      onboarding_completed: true,
      onboarding_replay: false,
    });
    if (!saved) { setBanner(false); return; }
    if (skipped) {
      trackUiEvent({ type: "onboarding_skipped", step, is_replay: isReplay });
    } else {
      trackUiEvent({
        type: "onboarding_completed",
        selected_model: chosen?.id ?? config.model ?? null,
        enabled_presets: saved.text_formatting?.enabled_presets ?? enabledPresets,
        download_started: downloadStarted,
        is_replay: isReplay,
      });
    }
    onNavigate(onboardingExitTab(config, models, downloading));
  }

  async function next() {
    if (step !== 3) await save({ onboarding_step: step + 1 });
    else await finish(false);
  }

  async function choose(model: ModelInfo) {
    setFailed(null);
    setPicked(model.id);
    // Not `save`: disabling the radios mid-write would drop keyboard focus.
    let reason = "";
    if (!await onConfigChanged({ onboarding_model: model.id }, (message) => { reason = message; })) {
      setPicked(null);
      setFailed(reason);
    }
  }

  async function togglePreset(id: string) {
    setFailed(null);
    let reason = "";
    if (!await onConfigChanged((current) => {
      const currentPresets = current.text_formatting?.enabled_presets ?? [];
      const nextPresets = currentPresets.includes(id)
        ? currentPresets.filter((item) => item !== id)
        : [...currentPresets, id];
      return { text_formatting: { enabled_presets: nextPresets } as TextFormattingConfig };
    }, (message) => { reason = message; })) {
      setFailed(reason);
    }
  }

  async function begin() {
    if (!chosen || saving.current) return;
    if (chosen.downloaded) {
      // The current local model already works; reloading it only costs time.
      if (chosen.id !== config.model || cloud) {
        saving.current = true;
        setBusy(true);
        const ok = await actions.selectModel(chosen, cloud);
        saving.current = false;
        setBusy(false);
        if (!ok) return;
      }
    } else if (!inFlight.includes(chosen.id)) {
      // Persist the choice before launching. The download itself does not hold
      // navigation and continues if the window is hidden or the flow is skipped.
      if (!await save({ onboarding_model: chosen.id })) return;
      startedDownload.current = true;
      void actions.startDownload(chosen, "onboarding");
    }
    await save({ onboarding_step: 2 });
  }

  const { keys, shortcutNotice, manualHint } = dictationControls(config, runtime?.linux_input);
  if (!active) {
    if (!banner) return <ModelActionOverlays actions={actions}/>;
    const model = models.find((item) => item.id === (inFlight[0] ?? config.model));
    const ready = runtime?.active_engine === "cloud-stt"
      || (model?.downloaded && (runtime?.loaded_model === model.id || runtime?.model_loads_on_demand));
    const downloadFailed = actions.status?.kind === "error";
    return <Card pad="rows" className="window-banner">
      <div className="window-banner__copy" role={downloadFailed ? "alert" : "status"} ref={bannerCopy} tabIndex={-1}>
        <strong>{downloading ? t("Скачивается {p0}", { p0: model?.label ?? "" }) : !ready ? t("Для диктовки нужна модель") : shortcutNotice ? t("Горячая клавиша") : t("Можно диктовать")}</strong>
        <p>{downloadFailed ? actions.status?.text : shortcutNotice ?? (downloading
          ? t("Пока модель скачивается, поставьте курсор в любое текстовое поле. После загрузки нажмите {p0}.", { p0: keys.join(" + ") })
          : ready ? t("Поставьте курсор в любое текстовое поле и нажмите {p0}.", { p0: keys.join(" + ") })
          : t("Скачайте модель в разделе «Модели», затем нажмите горячую клавишу."))}</p>
        {!downloadFailed && manualHint && <p>{manualHint}</p>}
        {downloading && <progress aria-label={t("Скачивание модели")} max={progress?.total ?? undefined} value={progress?.total && progress.model === model?.id ? progress.downloaded : undefined}/>}
      </div>
      {downloading ? <button className="btn btn--ghost" type="button" onClick={() => void actions.cancelDownload(inFlight[0])}>{t("Отменить скачивание")}</button>
        : (!ready || downloadFailed) && <button className="btn btn--primary" type="button" onClick={() => onNavigate("models")}>{t("Открыть модели")}</button>}
      <button className="btn btn--ghost btn--icon" type="button" aria-label={t("Закрыть подсказку")} onClick={() => setBanner(false)}><Icon name="x" size={14}/></button>
    </Card>;
  }

  const titles = [shortcutNotice || manualHint ? t("Как пользоваться") : t("Нажали. Сказали. Текст уже там."), t("Одна модель, чтобы начать"), t("Ваше сочетание"), t("Словари и запуск")];
  const cloudNote = t("У вас настроено облачное распознавание: запись отправляется выбранному сервису. Выбор локальной модели вернёт распознавание на этот компьютер.");
  const leads = [
    cloud ? cloudNote : null,
    t("Выберите модель для своего языка. Модель не того языка может распознать бессмыслицу. Остальные модели останутся в каталоге."),
    shortcutNotice ? t("Проверьте назначение горячей клавиши.") : t("Сочетание уже работает. Можно оставить его или выбрать своё."),
    t("Включите полезные наборы терминов и проверьте поведение при старте. Всё это можно поменять позже."),
  ];
  const disk = chosen ? assessments.values[chosen.id] : undefined;
  const insufficient = !chosen?.downloaded && disk?.download?.insufficient;
  const chosenDownloading = !!chosen && inFlight.includes(chosen.id);
  const primary = busy ? t("Сохранение…")
    : step === 3 ? t("Начать диктовать")
    : step !== 1 || chosenDownloading ? t("Дальше")
    : !chosen?.downloaded ? (cloud ? t("Скачать и перейти на локальную") : t("Скачать и продолжить"))
    : cloud ? t("Перейти на локальную модель") : t("Дальше");

  return <div className="onboarding" data-moving={moving} data-testid="onboarding">
    {toolbarTarget && createPortal(<div className="onboarding__toolbar">
      <UiLanguagePicker value={config.ui_language} onConfigChanged={onConfigChanged}/>
      <button className="btn btn--ghost btn--icon" type="button" aria-label={t("Переключить тему")} onClick={onToggleTheme}><Icon name={config.theme === "light" ? "sun" : "moon"} size={15}/></button>
      <button className="btn btn--ghost" type="button" disabled={busy} onClick={() => void finish(true)}>{t("Пропустить введение")}</button>
    </div>, toolbarTarget)}
    <div className="onboarding__stage" key={step}>
      <div className="onboarding__progress" aria-label={t("Шаг {p0} из {p1}", { p0: step + 1, p1: 4 })}>
        <div className="onboarding__bars" aria-hidden="true">
          {[0, 1, 2, 3].map((index) => <span key={index} className={`onboarding__bar${index <= step ? " onboarding__bar--done" : ""}`}/>)}
        </div>
        <span className="onboarding__counter">{t("Шаг {p0} из {p1}", { p0: step + 1, p1: 4 })}</span>
      </div>
      <header className="onboarding__heading">
        <h1 ref={heading} tabIndex={-1}>{titles[step]}</h1>
        {leads[step] && <p>{leads[step]}</p>}
      </header>
      {step === 0 && <div className="onboarding__grid">
        <Card pad="rows"><Icon name="play" size={26}/><h2>{t("Сочетание")}</h2><div className="onboarding__keys">{keys.map((key, index) => <Fragment key={`${key}-${index}`}><kbd className="kbd">{key}</kbd>{index < keys.length - 1 && <span className="onboarding__plus" aria-hidden="true">+</span>}</Fragment>)}</div><p>{shortcutNotice ?? (config.recording_mode === "push_to_talk" ? t("Говорите, удерживая сочетание. Отпустите, чтобы закончить.") : t("Одно нажатие начинает запись, второе заканчивает."))}</p></Card>
        <Card pad="rows"><div className="onboarding__speech" aria-hidden="true">{SPEECH_BARS.map((bar, index) => <i key={index} style={{ height: bar.height, opacity: bar.opacity, animationDelay: bar.delay, animationDuration: bar.duration }}/>)}</div><h2>{t("Речь")}</h2><p>{cloud ? t("Сейчас запись отправляется выбранному облачному сервису.") : t("Говорите как обычно. При локальном распознавании голос никуда не отправляется.")}</p></Card>
        <Card pad="rows"><Icon name="text" size={26}/><h2>{manualHint ? t("Ручная вставка") : t("Текст в поле")}</h2><p>{manualHint || t("Готовый текст появляется там, где курсор.")}</p></Card>
      </div>}
      {step === 1 && <>
        {modelsLoading ? <p role="status">{t("Загрузка…")}</p> : <div className="onboarding__grid" role="radiogroup" aria-label={t("Модель распознавания")}>
          {choices.map((model) => <ModelChoice key={model.id} model={model} selected={chosen?.id === model.id} disabled={downloading} onChoose={() => void choose(model)}/>)}
        </div>}
        {!modelsLoading && !choices.length && <div>
          <p className="inline-error" role="alert">{t("Не удалось получить список моделей. Откройте каталог или попробуйте ещё раз.")}</p>
          <button className="btn btn--ghost" type="button" onClick={onRetryModels}>{t("Повторить")}</button>
        </div>}
        {cloud && <p className="onboarding__note">{cloudNote}</p>}
        <p className="onboarding__note">{t("Скачивание пойдёт в фоне. «Пропустить шаг» не начинает загрузку.")}</p>
        {insufficient && <p className="inline-error" role="alert">{downloadSpaceText(disk)}</p>}
      </>}
      {step === 2 && <div className="card-stack">
        <Card pad="rows"><div className="capture-row"><div className="set-cell"><span className="set-label">{t("Горячая клавиша")}</span><HotkeyDisplay linuxInput={runtime?.linux_input} recordingMode={config.recording_mode} hotkey={config.hotkey} onConfigChanged={onConfigChanged}/></div><div className="vrule"/><div className="set-cell"><span className="set-label">{t("Режим записи")}</span><RecordingModeSegmented hotkey={config.hotkey} value={config.recording_mode ?? "toggle"} onConfigChanged={onConfigChanged}/></div></div></Card>
        <Card pad="rows"><span className="set-label">{t("Микрофон")}</span>{microphonesLoading ? <span role="status">{t("Загрузка…")}</span>
          : <MicPicker linux={!!runtime?.linux_input} microphone={config.microphone} microphones={microphones} onConfigChanged={onConfigChanged}/>}<p>{t("Проверьте микрофон сейчас, чтобы получить системное разрешение до первой диктовки.")}</p></Card>
        {manualHint && <p className="onboarding__note">{manualHint}</p>}
        {runtime?.os === "macos" && <AccessibilityNotice/>}
      </div>}
      {step === 3 && <div className="onboarding__final">
        <section className="onboarding__section">
          <div className="onboarding__section-head">
            <span className="set-label">{t("Встроенные словари")}</span>
            <span className="onboarding__section-note">{t("Помогают точнее писать названия инструментов и сервисов")}</span>
          </div>
          <div className="onboarding__grid">
            {presets.map((preset) => {
              const meta = presetLabel(preset.id);
              const enabled = enabledPresets.includes(preset.id);
              return <Card key={preset.id} pad="rows" className={`onboarding__preset${enabled ? " onboarding__preset--selected" : ""}`}>
                <button type="button" className="onboarding__preset-btn" aria-pressed={enabled} onClick={() => void togglePreset(preset.id)}>
                  <div className="onboarding__choice-head">
                    <h2>{meta.name}</h2>
                    <SelectionMark checked={enabled}/>
                  </div>
                  <p>{meta.description}</p>
                  <div className="onboarding__preset-bottom">
                    {(PRESET_SAMPLES[preset.id]?.length ?? 0) > 0 && <div className="onboarding__samples">
                      {PRESET_SAMPLES[preset.id].map((sample) => <span key={sample} className="onboarding__sample mono">{sample}</span>)}
                    </div>}
                    <div className="onboarding__choice-foot">
                      <span className="mono">{preset.count !== null ? `${preset.count} ${tPlural(preset.count, ["термин", "термина", "терминов"])}` : ""}</span>
                    </div>
                  </div>
                </button>
              </Card>;
            })}
          </div>
        </section>
        <Card pad="rows" className="onboarding__options">
          {!runtime?.portable && <div className="onboarding__option-row">
            <div className="onboarding__option-label">
              <span>{t("Запускать вместе с системой")}</span>
            </div>
            <Switch on={config.auto_start ?? false} label={t("Запускать вместе с системой")} onChange={(checked) => void onConfigChanged({ auto_start: checked })}/>
          </div>}
          <div className="onboarding__option-row">
            <div className="onboarding__option-label">
              <span>{t("Звук в начале и конце записи")}</span>
              <Hint text={t("Звуковое сопровождение о начале и завершении записи.")}/>
            </div>
            <Switch on={config.sound_feedback ?? true} label={t("Звук в начале и конце записи")} onChange={(checked) => void onConfigChanged({ sound_feedback: checked })}/>
          </div>
        </Card>
      </div>}
      {failed !== null && <p className="inline-error" role="alert">{t("Не удалось сохранить настройку: {p0}", { p0: failed })}</p>}
      <footer className="onboarding__actions">
        {step > 0 && <button className="btn btn--ghost" type="button" disabled={busy} onClick={() => void save({ onboarding_step: step - 1 })}>{t("Назад")}</button>}
        {step === 1 && <button className="btn btn--ghost" type="button" disabled={busy} onClick={() => void next()}>{t("Пропустить шаг")}</button>}
        <button className="btn btn--primary" type="button" disabled={busy || (step === 1 && (modelsLoading || !chosen || !!insufficient))} onClick={() => void (step === 1 ? begin() : next())}>{primary}</button>
      </footer>
    </div>
    <svg className="onboarding__waves" viewBox="0 0 1440 600" preserveAspectRatio="none" aria-hidden="true">
      <path d="M-720 300 C-360 100 0 500 360 300 S1080 100 1440 300 S2160 500 2520 300 L2520 650 H-720Z"/>
      <path d="M-720 360 C-360 180 0 540 360 360 S1080 180 1440 360 S2160 540 2520 360 L2520 650 H-720Z"/>
      <path d="M-720 430 C-360 270 0 590 360 430 S1080 270 1440 430 S2160 590 2520 430 L2520 650 H-720Z"/>
    </svg>
    <ModelActionOverlays actions={actions}/>
  </div>;
}
