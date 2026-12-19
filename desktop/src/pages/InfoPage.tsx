import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { invoke, subscribe } from "../bridge";
import { checkUpdate } from "../bridge/updates";
import type { ConfigResult, LinuxInput, UpdateDownloadProgress, UpdateInfo } from "../bridge/types";
import { Card, CardHead, PageHeader, SectionLabel, Switch } from "../components/Shell";
import { Icon } from "../components/Icon";
import { Hint } from "../components/Hint";
import { confirmDestructive } from "../components/ConfirmDialog";
import { CustomSelect, type SelectOption } from "../components/CustomSelect";
import { t } from "../i18n";
import { FeedbackCard } from "./FeedbackCard";
import { dictationControls } from "./runtimePresentation";
import { WhatsNewDialog } from "../components/WhatsNewDialog";
import { formatFileSize, formatMb } from "./fileSize";

function KbdSequence({ keys }: { keys: string[] }) {
  return <span style={{ display: "inline-flex", alignItems: "center", gap: 4, flexWrap: "wrap" }}>{keys.map((key, i) => <span key={`${key}-${i}`} style={{ display: "inline-flex", alignItems: "center", gap: 4 }}><span className="kbd">{key}</span>{i < keys.length - 1 && <span style={{ color: "var(--ink-mute)" }}>+</span>}</span>)}</span>;
}

function HelpCard({ title, icon, children, accent = false }: { title: string; icon?: string; children: ReactNode; accent?: boolean }) {
  return (
    <Card accent={accent} style={{ minWidth: 0 }}>
      <CardHead title={title} icon={icon}/>
      {children}
    </Card>
  );
}

function InfoRow({ label, value }: { label: string; value: ReactNode }) {
  return <div style={{ display: "flex", justifyContent: "space-between", gap: 12, padding: "8px 0", borderBottom: "1px solid var(--line-soft)", font: "500 12px/1.25 var(--font-sans)" }}><span style={{ color: "var(--ink-mute)" }}>{label}</span><span style={{ color: "var(--ink)", textAlign: "right" }}>{value}</span></div>;
}

function PipelineStep({ index, title, detail, icon }: { index: number; title: string; detail: string; icon: string }) {
  return (
    <div style={{ padding: 14, borderRadius: "var(--radius)", background: "var(--bg-2)", border: "1px solid var(--line)" }}>
      <div className="flex-row" style={{ gap: 8, marginBottom: 8 }}>
        <span style={{ font: "500 10px/1 var(--font-mono)", color: "var(--ink-mute)", background: "var(--bg-4)", padding: "2px 6px", borderRadius: "var(--radius-xs)" }}>{index}</span>
        <span className="card-icon" style={{ width: 26, height: 26, color: "var(--accent-text)" }}><Icon name={icon} size={13}/></span>
        <span style={{ font: "600 13px/1.2 var(--font-sans)", color: "var(--ink)" }}>{title}</span>
      </div>
      <div style={{ font: "400 12px/1.5 var(--font-sans)", color: "var(--ink-mute)" }}>{detail}</div>
    </div>
  );
}

type UpdateState =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "current" }
  | { kind: "available"; info: UpdateInfo }
  | { kind: "downloading"; info: UpdateInfo; progress: UpdateDownloadProgress | null }
  | { kind: "error"; message: string };

function downloadStatus(progress: UpdateDownloadProgress | null) {
  if (!progress) return t("Скачиваем обновление. Приложение перезапустится само.");
  const downloaded = formatMb(progress.downloaded);
  return progress.total
    ? t("Скачано {p0} из {p1}. Приложение перезапустится само.", { p0: downloaded, p1: formatMb(progress.total) })
    : t("Скачано {p0}. Приложение перезапустится само.", { p0: downloaded });
}

// An update is never installed by itself: downloading starts only on an
// explicit click, either here or on the update notice's «Обновить сейчас»,
// which opens this page with `installRequested`. The check when the page opens
// is silent (a network error alone is not worth showing) unless that request
// is waiting on it; then a failure is reported, since the user asked to update.
function UpdatesCard({ version, config, onConfigChanged, installRequested = false, onInstallRequestHandled }: { version?: string | null; config: ConfigResult | null; onConfigChanged?: (partial: Partial<ConfigResult>, onError?: (message: string) => void) => Promise<ConfigResult | null>; installRequested?: boolean; onInstallRequestHandled?: () => void }) {
  const [state, setState] = useState<UpdateState>({ kind: "idle" });
  const [showNotes, setShowNotes] = useState(false);
  const [savingChannel, setSavingChannel] = useState(false);
  const requestGeneration = useRef(0);
  const receiveBeta = config?.receive_beta_updates === true;
  const configReady = config !== null;
  const invalidateCheck = useCallback(() => { requestGeneration.current++; }, []);
  // Read by the check on open: a requested install must report a failed check.
  const installRequestedRef = useRef(installRequested);
  installRequestedRef.current = installRequested;

  const check = useCallback(async (loud: boolean) => {
    const generation = ++requestGeneration.current;
    setState({ kind: "checking" });
    try {
      const info = await checkUpdate(receiveBeta);
      if (generation !== requestGeneration.current) return;
      setState(info.available ? { kind: "available", info } : { kind: "current" });
    } catch (e) {
      if (generation !== requestGeneration.current) return;
      const message = e instanceof Error ? e.message : String(e);
      // A silent check on open must not shout about a missing network.
      setState(loud ? { kind: "error", message } : { kind: "idle" });
    }
  }, [receiveBeta]);

  useEffect(() => {
    if (!configReady) return;
    void check(installRequestedRef.current);
    return invalidateCheck;
  }, [check, invalidateCheck, receiveBeta, configReady]);

  async function changeChannel(beta: boolean) {
    if (!onConfigChanged) return;
    setSavingChannel(true);
    invalidateCheck();
    setState({ kind: "idle" });
    let reason = "";
    try {
      const saved = await onConfigChanged({ receive_beta_updates: beta }, (message) => { reason = message; });
      // The saved choice starts its own check; after a failure the card says why.
      if (!saved) setState({ kind: "error", message: reason || t("Не удалось сохранить настройку. Попробуйте ещё раз.") });
    } finally {
      setSavingChannel(false);
    }
  }

  useEffect(() => {
    const unlisten = subscribe<UpdateDownloadProgress>("update-download-progress", (progress) => {
      setState((current) => current.kind === "downloading" ? { ...current, progress } : current);
    });
    return () => unlisten();
  }, []);

  async function install(info: UpdateInfo) {
    setState({ kind: "downloading", info, progress: null });
    try {
      // On success the application restarts and we never return here.
      await invoke("install_update");
    } catch (e) {
      setState({ kind: "error", message: e instanceof Error ? e.message : String(e) });
    }
  }

  // The update notice asked to install: start once the check confirms the
  // update, so the download shows here. Any outcome of the check uses the
  // request up; a later visit to this page must not install by itself.
  useEffect(() => {
    if (!installRequested || state.kind === "idle" || state.kind === "checking") return;
    onInstallRequestHandled?.();
    if (state.kind === "available") void install(state.info);
  }, [installRequested, state, onInstallRequestHandled]);

  const busy = savingChannel || state.kind === "checking" || state.kind === "downloading";
  const percent = state.kind === "downloading" && state.progress?.total
    ? Math.round((state.progress.downloaded / state.progress.total) * 100)
    : null;

  return (
    <HelpCard title={t("Обновления")} icon="download">
      <div style={{ display: "grid", gap: 0 }}>
        <InfoRow label={t("Установленная версия")} value={<span className="mono">{version ?? "0.0.0"}</span>}/>
        <InfoRow label={t("Получать бета-сборки")} value={<Switch on={receiveBeta} label={t("Получать бета-сборки")} disabled={!config || !onConfigChanged || savingChannel || state.kind === "downloading"} onChange={(beta) => void changeChannel(beta)}/>}/>
        {state.kind === "available" && <InfoRow label={t("Доступна версия")} value={<span className="mono" style={{ color: "var(--accent-text)" }}>{state.info.version}</span>}/>}
        {state.kind === "available" && state.info.date && <InfoRow label={t("Опубликована")} value={state.info.date.slice(0, 10)}/>}
      </div>
      <p style={{ margin: "12px 0 0", font: "400 11.5px/1.4 var(--font-sans)", color: "var(--ink-mute)" }}>{t("По умолчанию доступны только стабильные версии. Бета-сборки позволяют раньше попробовать изменения и могут содержать ошибки.")}</p>

      {state.kind === "available" && state.info.notes && (
        <div style={{ marginTop: 12 }}>
          <SectionLabel>{t("Что нового")}</SectionLabel>
          <div style={{ maxHeight: 180, overflow: "auto", padding: "10px 12px", borderRadius: "var(--radius-sm)", background: "var(--bg-2)", border: "1px solid var(--line)", font: "400 12px/1.55 var(--font-sans)", color: "var(--ink-dim)", whiteSpace: "pre-wrap" }}>
            {state.info.notes}
          </div>
        </div>
      )}

      {state.kind === "downloading" && (
        <div style={{ marginTop: 12 }}>
          <div style={{ position: "relative", height: 4, borderRadius: 999, background: "var(--bg-4)", overflow: "hidden" }}>
            {percent != null
              ? <div style={{ position: "absolute", inset: 0, width: `${percent}%`, background: "var(--accent)", borderRadius: 999, transition: "width 200ms ease" }}/>
              : <div style={{ position: "absolute", inset: 0, width: "40%", background: "linear-gradient(90deg, transparent, var(--accent), transparent)", animation: "progress-sweep 1.15s ease-in-out infinite", borderRadius: 999 }}/>}
          </div>
          <p style={{ margin: "8px 0 0", font: "400 11.5px/1.4 var(--font-sans)", color: "var(--ink-mute)" }}>
            {downloadStatus(state.progress)}
          </p>
        </div>
      )}

      {state.kind === "current" && <p style={{ margin: "12px 0 0", font: "400 11.5px/1.4 var(--font-sans)", color: "var(--ink-mute)" }}>{t("Установлена последняя версия.")}</p>}
      {state.kind === "error" && <p style={{ margin: "12px 0 0", font: "400 11.5px/1.4 var(--font-sans)", color: "var(--err)" }}>{state.message}</p>}

      <div className="flex-row" style={{ gap: 8, marginTop: 12, flexWrap: "wrap" }}>
        <button className="btn btn--ghost" type="button" onClick={() => setShowNotes(true)}>{t("Что нового")}</button>
        <button className="btn btn--ghost" type="button" disabled={busy} onClick={() => void check(true)}>
          <Icon name="refresh" size={13}/> {state.kind === "checking" ? t("Проверяем…") : t("Проверить обновления")}
        </button>
        {state.kind === "available" && (
          <button className="btn btn--primary" type="button" disabled={busy} onClick={() => void install(state.info)}>
            <Icon name="download" size={13}/>  {t("Обновить до")} {state.info.version}
          </button>
        )}
      </div>
      {showNotes && <WhatsNewDialog ready onClose={() => setShowNotes(false)}/>}
    </HelpCard>
  );
}

const LOG_LEVELS = ["error", "warn", "info", "debug", "trace"] as const;

// Long enough to reach another window, short enough that nobody waits for it.
const PASTE_TEST_DELAY_SECONDS = 3;

// Diagnosing somebody else's problem rests on what they send you: the log level
// and an environment summary. Saved recordings are a setting of their own,
// kept out of the logs folder so a shared log never carries a voice.
function DiagnosticsCard({ config, onConfigChanged }: { config: ConfigResult | null; onConfigChanged?: (partial: Partial<ConfigResult>, onError?: (message: string) => void) => Promise<ConfigResult | null> }) {
  const [report, setReport] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [logsBytes, setLogsBytes] = useState<number | null>(null);
  const [pasteCountdown, setPasteCountdown] = useState<number | null>(null);
  const [pasteResult, setPasteResult] = useState<string | null>(null);
  const logLevel = config?.log_level ?? "info";
  const saveRecordings = config?.debug_save_recordings ?? false;
  const overlayDiag = config?.debug_overlay_diag ?? false;

  // The size is read when the page opens and after a cleanup. It changes by a
  // megabyte a week; there is no point watching it in real time.
  useEffect(() => {
    void invoke<number>("logs_size").then(setLogsBytes).catch(() => setLogsBytes(null));
  }, []);

  // Clearing takes two clicks: the logs are the only trace of a problem that
  // has already happened, and a mis-click erases exactly what brought the person
  // to this page.
  async function clearLogs() {
    if (!await confirmDestructive(t("Очистить логи? Это действие нельзя отменить."), t("Очистить"))) return;
    try {
      setLogsBytes(await invoke<number>("clear_logs"));
    } catch {
      // An auxiliary action: there is nothing here worth failing over.
    }
  }

  // The paste test runs the real delivery pipeline, so it needs a real
  // target — and clicking the button puts focus on Sotto, which would make
  // the text land in this very window. The countdown is the window in which
  // to focus the application the test is meant to reach.
  useEffect(() => {
    if (pasteCountdown === null) return;
    if (pasteCountdown > 0) {
      const timer = window.setTimeout(() => setPasteCountdown(pasteCountdown - 1), 1000);
      return () => window.clearTimeout(timer);
    }
    let cancelled = false;
    void invoke<string>("test_paste")
      .then((ok) => { if (!cancelled) setPasteResult(ok); })
      .catch((e) => { if (!cancelled) setPasteResult(e instanceof Error ? e.message : String(e)); })
      .finally(() => { if (!cancelled) setPasteCountdown(null); });
    return () => { cancelled = true; };
  }, [pasteCountdown]);

  async function copyReport() {
    try {
      const text = await invoke<string>("get_diagnostics");
      setReport(text);
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch (e) {
      setReport(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <HelpCard title={t("Диагностика")} icon="info">
      <div style={{ display: "grid", gap: 0 }}>
        <InfoRow
          label={t("Подробность логов")}
          value={
            <div style={{ width: 150 }}>
              <CustomSelect<string>
                value={logLevel}
                disabled={!onConfigChanged}
                options={LOG_LEVELS.map<SelectOption<string>>((level) => ({ value: level, label: level }))}
                onChange={(next) => void onConfigChanged?.({ log_level: next as ConfigResult["log_level"] })}
              />
            </div>
          }
        />
        <InfoRow
          label={t("Размер логов")}
          value={
            <span style={{ color: "var(--ink-mute)", font: "500 11.5px/1 var(--font-mono)" }}>
              {logsBytes === null ? "—" : formatFileSize(logsBytes)}
            </span>
          }
        />
        <InfoRow
          label={t("Аудиозаписи")}
          value={
            <Hint text={t("Включаются в «Настройки → Дополнительно». Нужны, чтобы воспроизвести жалобу «распознало не то»: запись можно прослушать в истории.")}>
              <span style={{ color: "var(--ink-mute)", font: "500 11.5px/1 var(--font-sans)" }}>{saveRecordings ? t("включено") : t("выключено")}</span>
            </Hint>
          }
        />
        <InfoRow
          label={t("Диагностика оверлея")}
          value={
            <Hint text={t("Писать в лог стили и список окон на каждом показе и скрытии оверлея. Нужно только для разбора мигающей системной рамки; в логи попадают заголовки открытых окон.")}>
            <label className="checkbox-row" style={{ justifyContent: "flex-end" }}>
              <input className="checkbox" type="checkbox" checked={overlayDiag} disabled={!onConfigChanged} onChange={(e) => void onConfigChanged?.({ debug_overlay_diag: e.target.checked })}/>
              <span style={{ color: "var(--ink-mute)", font: "500 11.5px/1 var(--font-sans)" }}>{overlayDiag ? t("включено") : t("выключено")}</span>
            </label>
            </Hint>
          }
        />
      </div>
      <div className="flex-row" style={{ gap: 8, marginTop: 12, flexWrap: "wrap" }}>
        <button className="btn btn--ghost" type="button" onClick={() => void invoke("open_diagnostics_folder").catch(() => {})}>
          <Icon name="folder" size={12}/>  {t("Открыть папку логов")} </button>
        <button className="btn btn--ghost" type="button" onClick={() => void copyReport()}>
          <Icon name="copy" size={12}/> {copied ? t("Скопировано") : t("Скопировать сводку")}
        </button>
        <button className="btn btn--ghost" type="button" onClick={() => void clearLogs()}>
          <Icon name="trash" size={12}/> {t("Очистить логи")}
        </button>
        <Hint text={t("Кладёт пробный текст в буфер и вставляет его в активное окно тем же путём, что и диктовка. Отделяет поломку вставки от поломки распознавания.")}>
          <button
            className="btn btn--ghost"
            type="button"
            data-testid="paste-test"
            disabled={pasteCountdown !== null}
            onClick={() => { setPasteResult(null); setPasteCountdown(PASTE_TEST_DELAY_SECONDS); }}
          >
            <Icon name="test" size={12}/> {pasteCountdown === null
              ? t("Проверить вставку")
              : pasteCountdown > 0
                ? t("Переключитесь в нужное окно… {p0}", { p0: pasteCountdown.toString() })
                : t("Вставляю…")}
          </button>
        </Hint>
      </div>
      {pasteResult && (
        <p data-testid="paste-test-result" style={{ margin: "10px 0 0", font: "400 11.5px/1.5 var(--font-sans)", color: "var(--ink-mute)" }}>{pasteResult}</p>
      )}
      {report && (
        <pre style={{ margin: "12px 0 0", padding: 10, background: "var(--bg-2)", border: "1px solid var(--line)", borderRadius: "var(--radius)", font: "500 11px/1.5 var(--font-mono)", color: "var(--ink-mute)", whiteSpace: "pre-wrap", overflowX: "auto" }}>{report}</pre>
      )}
    </HelpCard>
  );
}

export function InfoPage({ version, config, linuxInput, onConfigChanged, onStartOnboarding, installRequested, onInstallRequestHandled }: { version?: string | null; config: ConfigResult | null; linuxInput?: LinuxInput; onConfigChanged?: (partial: Partial<ConfigResult>, onError?: (message: string) => void) => Promise<ConfigResult | null>; onStartOnboarding?: () => void; installRequested?: boolean; onInstallRequestHandled?: () => void }) {
  const pipelineMode = config?.ai_processing?.pipeline_mode ?? "local";
  const { keys, shortcutNotice, manualHint, grantRequired } = dictationControls(config, linuxInput);
  const recordingMode = config?.recording_mode === "push_to_talk" ? t("Удержание клавиш") : t("Переключатель");
  const llmThreshold = config?.ai_processing?.llm_min_duration_seconds ?? 0;

  const instructions = [
    t("Откройте окно, куда нужно вставить результат."),
    shortcutNotice ?? t("Нажмите горячую клавишу и продиктуйте фразу."),
    shortcutNotice
      ? t("Запустить и остановить диктовку также можно из меню в трее.")
      : t("Остановите запись тем же hotkey или отпустите клавиши в режиме удержания."),
    manualHint || t("Дождитесь обработки: текст вставится автоматически, если включен auto-paste."),
  ];
  const pipelineSteps = [
    { icon: "kbd", title: t("Горячая клавиша"), detail: shortcutNotice ?? (linuxInput ? t("Во время диктовки оставьте курсор в нужном поле.") : t("Приложение слушает глобальный hotkey, не забирая фокус у текущего окна. При старте запоминается окно, куда потом нужно вставить текст.")) },
    { icon: "mic", title: t("Запись и overlay"), detail: linuxInput?.wayland ? t("Во время записи появляется оверлей или системное уведомление.") : t("Микрофон пишет фразу, поверх экрана появляется компактный overlay с уровнем звука и кнопкой отмены.") },
    pipelineMode === "cloud"
      ? { icon: "cpu", title: t("Облачное распознавание"), detail: t("Запись отправляется выбранному провайдеру распознавания речи.") }
      : { icon: "cpu", title: t("Локальное распознавание"), detail: t("Аудио распознается локальной моделью. На этом этапе появляется сырой текст без ручной правки.") },
    { icon: "wand", title: t("Форматирование"), detail: t("Локальные правила удаляют заполнители, слова-паразиты, повторы, лишние пробелы и добавляют базовую пунктуацию.") },
    { icon: "spark", title: t("LLM-этап"), detail: pipelineMode === "local" ? t("В текущем режиме LLM пропускается: итогом становится локально отформатированный текст.") : llmThreshold > 0 ? t("Если запись не короче {p0} с, текст отправляется выбранному LLM-провайдеру. При таймауте используется локальный текст.", { p0: llmThreshold }) : t("Текст отправляется выбранному LLM-провайдеру. При таймауте используется локальный текст.") },
    { icon: "copy", title: t("Вставка и история"), detail: manualHint || (linuxInput ? t("Текст вставляется в активное поле и сохраняется в истории.") : t("Готовый текст вставляется в исходное окно, а запись сохраняется в истории вместе с raw/formatted/final версиями и статистикой обработки.")) },
  ];

  return (
    <div className="page">
      <PageHeader
        title={t("Справка")}
        actions={onStartOnboarding && <button type="button" className="btn btn--ghost" onClick={onStartOnboarding}>{t("Пройти введение ещё раз")}</button>}
      />

      <div style={{ display: "grid", gridTemplateColumns: "minmax(0, 1.15fr) minmax(280px, .85fr)", gap: 14, marginBottom: 14 }} className="help-top">
        <HelpCard title={t("Как пользоваться")} icon="play" accent>
          <div style={{ display: "grid", gap: 10 }}>
            {instructions.map((text, i) => <div key={text} style={{ display: "grid", gridTemplateColumns: "22px 1fr", gap: 14, alignItems: "start", padding: "10px 0", borderBottom: i < 3 ? "1px solid var(--line-soft)" : "none" }}><span style={{ width: 22, height: 22, borderRadius: "50%", background: "var(--accent-soft)", color: "var(--accent-text)", display: "grid", placeItems: "center", font: "600 11px/1 var(--font-mono)" }}>{i + 1}</span><span style={{ font: "500 13.5px/1.55 var(--font-sans)", color: "var(--ink)" }}>{text}</span></div>)}
          </div>
        </HelpCard>

        <HelpCard title={t("Текущие команды")} icon="kbd">
          <div style={{ display: "grid", gap: 0 }}>
            <InfoRow label={t("Начать / остановить")} value={shortcutNotice ? t("Не назначено") : <KbdSequence keys={keys}/>}/>
            {linuxInput
              ? <InfoRow label={t("Отменить запись")} value="Sotto --cancel-dictation"/>
              : <InfoRow label={t("Отменить overlay")} value={<KbdSequence keys={["Esc"]}/>}/>}
            {linuxInput && <p className="hotkey-display__note">{t("Для AppImage замените Sotto в командах полным путём к файлу AppImage в кавычках.")}</p>}
            <InfoRow label={t("Режим записи")} value={recordingMode}/>
            <InfoRow label={t("Автовставка")} value={grantRequired ? t("Нужно разрешение Wayland") : manualHint ? t("Выключена") : t("Включена")}/>
          </div>
          {/* The "in … mode recording runs …" line is gone: the mode itself is
              on the row above, and how it works is written in the hint on
              «Режим записи» in settings, in the same place it is switched. */}
        </HelpCard>
      </div>

      <HelpCard title={t("Pipeline записи")} icon="spark">
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(250px, 1fr))", gap: 12 }}>
          {pipelineSteps.map((step, i) => <PipelineStep key={step.title} index={i + 1} title={step.title} detail={step.detail} icon={step.icon}/>) }
        </div>
      </HelpCard>

      <FeedbackCard/>

      <div style={{ display: "grid", gridTemplateColumns: "minmax(0, 1fr) minmax(280px, .85fr)", gap: 14, marginTop: 14 }} className="help-top">
        <DiagnosticsCard config={config} onConfigChanged={onConfigChanged}/>
        <UpdatesCard version={version} config={config} onConfigChanged={onConfigChanged} installRequested={installRequested} onInstallRequestHandled={onInstallRequestHandled}/>
      </div>

      <style>{`
        @media (max-width: 1100px) { .help-top { grid-template-columns: 1fr !important; } }
      `}</style>
    </div>
  );
}
