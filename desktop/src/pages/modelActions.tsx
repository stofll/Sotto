import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { invoke, subscribe } from "../bridge";
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { Icon } from "../components/Icon";
import { Hint } from "../components/Hint";
import type { ConfigResult, ModelInfo } from "../bridge/types";
import { t } from "../i18n";
import { loadThenPersistModel } from "./modelSelection";
import { formatFileSize } from "./fileSize";
import { downloadToastCopy, fallbackLanguage, type DownloadProgressEvent } from "./modelCatalog";

export type ModelOperationStatus = {
  kind: "loading" | "ok" | "error" | "info";
  text: string;
  detail?: string;
  progress?: number | null;
  closing?: boolean;
  /** The model id, if this operation can be interrupted. */
  cancelModel?: string;
};

// Downloads in flight across hook instances: the Models page and the
// introduction each run their own, and a download started in one must keep the
// other's card busy rather than offer a second download the backend rejects.
let sharedDownloads: readonly string[] = [];
const sharedListeners = new Set<() => void>();
function setSharedDownload(id: string, active: boolean) {
  sharedDownloads = active ? [...sharedDownloads, id] : sharedDownloads.filter((item) => item !== id);
  sharedListeners.forEach((listener) => listener());
}
function subscribeSharedDownloads(listener: () => void) {
  sharedListeners.add(listener);
  return () => { sharedListeners.delete(listener); };
}

type Params = {
  models: ModelInfo[];
  /** The id of the currently selected model — needed in order to roll back. */
  value: string;
  language?: string;
  onConfigChanged: (partial: Partial<ConfigResult>) => Promise<ConfigResult | null>;
  onModelsChanged: (models: ModelInfo[]) => void;
  /** Close the menu before showing the modal; on the catalog page there is
   *  nothing to close. */
  onBeforeDialog?: () => void;
  trackOwnDownloadsOnly?: boolean;
};

/** Model catalog operations and their confirmation/progress state. */
export function useModelActions({ models, value, language, onConfigChanged, onModelsChanged, onBeforeDialog, trackOwnDownloadsOnly = false }: Params) {
  // Lists rather than a single id: several downloads may be running, and
  // finishing the first cleared the "busy" mark from all the rest — the second
  // one's card offered «Скачать» again in the middle of its own download.
  const [deleting, setDeleting] = useState<string[]>([]);
  const [downloading, setDownloading] = useState<string[]>([]);
  const [status, setStatus] = useState<ModelOperationStatus | null>(null);
  const [pendingDownload, setPendingDownload] = useState<ModelInfo | null>(null);
  const [pendingDelete, setPendingDelete] = useState<ModelInfo | null>(null);
  const [pendingCache, setPendingCache] = useState<ModelInfo | null>(null);
  const [pendingSelect, setPendingSelect] = useState<ModelInfo | null>(null);
  const toastDismissTimer = useRef<number | null>(null);
  const toastRemoveTimer = useRef<number | null>(null);
  // Models whose cancellation has already been requested. Bytes sent before the
  // downloader noticed the flag are still in flight — and without this mark they
  // would bring the toast back to «Скачиваю…» with a cancel button on top of one
  // already pressed.
  const cancelRequested = useRef<Set<string>>(new Set());
  // The same list as in state but readable synchronously: state updates by the
  // next frame, while two quick clicks on one button happen within a single
  // frame.
  const inFlight = useRef<Set<string>>(new Set());
  const activeDownloads = useSyncExternalStore(subscribeSharedDownloads, () => sharedDownloads);
  // A download outlives the render that started it: activating the model on
  // completion must roll back to the model selected by then, not at the start.
  const latest = useRef({ value, language });
  useEffect(() => { latest.current = { value, language }; }, [value, language]);

  function clearToastTimers() {
    if (toastDismissTimer.current != null) window.clearTimeout(toastDismissTimer.current);
    if (toastRemoveTimer.current != null) window.clearTimeout(toastRemoveTimer.current);
    toastDismissTimer.current = null;
    toastRemoveTimer.current = null;
  }

  function dismissStatus() {
    clearToastTimers();
    setStatus((current) => current ? { ...current, closing: true } : current);
    toastRemoveTimer.current = window.setTimeout(() => {
      setStatus(null);
      toastRemoveTimer.current = null;
    }, 220);
  }

  function showStatus(next: ModelOperationStatus, dismissAfterMs?: number) {
    clearToastTimers();
    setStatus({ ...next, closing: false });
    if (dismissAfterMs != null) {
      toastDismissTimer.current = window.setTimeout(dismissStatus, dismissAfterMs);
    }
  }

  useEffect(() => () => clearToastTimers(), []);

  useEffect(() => {
    const unlisten = subscribe<DownloadProgressEvent>("model-download-progress", (payload) => {
      if (trackOwnDownloadsOnly && (!payload?.model || !inFlight.current.has(payload.model))) return;
      const modelLabel = models.find((item) => item.id === payload?.model)?.label ?? payload?.model ?? t("Модель");
      const others = [...inFlight.current].filter((id) => id !== payload?.model).length;
      const copy = downloadToastCopy(payload, modelLabel, [...cancelRequested.current], others);
      if (!copy) return;
      clearToastTimers();
      setStatus({ kind: "loading", closing: false, ...copy });
    });
    return () => { unlisten(); };
  }, [models, trackOwnDownloadsOnly]);

  // Esc closes the confirmation. `useOutsideClose` is no help here: by the time
  // the modal is shown the menu is already closed and its listener removed.
  useEffect(() => {
    if (!pendingDownload && !pendingDelete && !pendingSelect && !pendingCache) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setPendingDownload(null);
      setPendingDelete(null);
      setPendingSelect(null);
      setPendingCache(null);
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [pendingDownload, pendingDelete, pendingSelect, pendingCache]);

  // For a monolingual model the language is pinned to its own by the same patch
  // that saves the model itself: a separate write would leave a window in which
  // the config points at an impossible pair.
  function persistWithLanguageRule(model: ModelInfo) {
    const next = fallbackLanguage(model, latest.current.language);
    return (patch: Partial<ConfigResult>) => onConfigChanged(
      next ? { ...patch, language: next } : patch,
    );
  }

  /**
   * A click on a model.
   *
   * We ask before switching rather than after: changing the model unloads the
   * previous one from memory and fills memory with the new one — on a weak
   * machine that is seconds of waiting, and a user who mis-clicked would get
   * them for no reason at all.
   */
  function requestSelect(model: ModelInfo) {
    // Its own download is running — a click on the card stays silent: offering
    // to download what is already downloading means opening a dialog whose
    // button will do nothing.
    if (inFlight.current.has(model.id) || sharedDownloads.includes(model.id)) return;
    // A click on an already selected model changes nothing — there is nothing
    // to ask about.
    if (model.id === value) return;
    onBeforeDialog?.();
    // The engine cannot activate a model that is not downloaded, and a click on
    // one used to end in a red line saying "model tiny not downloaded". But
    // selecting a model is an intention to use it, not a mistake: we ask whether
    // to download it instead of reporting the impossible.
    if (!model.downloaded && !model.local) {
      setPendingDownload(model);
      return;
    }
    setPendingSelect(model);
  }

  async function selectModel(model: ModelInfo, force = false): Promise<boolean> {
    setPendingSelect(null);
    if (model.id === value && !force) return true;
    showStatus({ kind: "loading", text: t("Переключаю модель…") });
    try {
      await loadThenPersistModel(
        model.id,
        value,
        (modelId) => tauriInvoke("set_model", { model: modelId }),
        persistWithLanguageRule(model),
      );
      showStatus({ kind: "ok", text: t("Модель активна: {p0}", { p0: model.label }) }, 5000);
      return true;
    } catch (e) {
      console.warn("model selection failed; keeping the previous engine:", e);
      showStatus({ kind: "error", text: t("Не удалось активировать модель: {p0}", { p0: e instanceof Error ? e.message : String(e) }) }, 9000);
      return false;
    }
  }

  function requestDownload(model: ModelInfo) {
    onBeforeDialog?.();
    setPendingDownload(model);
  }

  function requestDelete(model: ModelInfo) {
    onBeforeDialog?.();
    setPendingDelete(model);
  }

  function requestCache(model: ModelInfo) {
    if (model.load_cache?.state === "preparing") {
      void changeCache(model, "cancel");
    } else {
      setPendingCache(model);
    }
  }

  async function changeCache(model: ModelInfo, action: "prepare" | "remove" | "cancel") {
    setPendingCache(null);
    if (action === "prepare") {
      onModelsChanged(models.map((item) => item.id === model.id && item.load_cache
        ? { ...item, load_cache: { ...item.load_cache, state: "preparing" } } : item));
    }
    showStatus({ kind: "loading", detail: model.label, text: action === "prepare"
      ? t("Подготавливаю кэш…") : action === "cancel" ? t("Отменяю…") : t("Удаляю кэш…") });
    try {
      await invoke("model_cache_action", { model: model.id, action });
      if (action === "cancel") {
        showStatus({ kind: "info", text: t("Отменяю…"), detail: model.label }, 5000);
      } else {
        showStatus({ kind: "ok", detail: model.label, text: action === "prepare"
          ? t("Кэш готов. Он включится при следующей загрузке модели.") : t("Кэш удалён") }, 5000);
      }
    } catch (error) {
      const code = error instanceof Error ? error.message : String(error);
      const text = code === "CACHE_CANCELLED" ? t("Подготовка отменена")
        : code === "CACHE_SPACE" ? t("Не хватает места")
        : code === "CACHE_BUSY" ? t("Дождитесь завершения другой операции и повторите попытку.")
        : code === "CACHE_ORIGINAL" ? t("Файлы модели не прошли проверку. Скачайте модель заново.")
        : action === "remove" ? t("Не удалось удалить кэш. Повторите попытку после выгрузки модели.")
        : t("Не удалось подготовить кэш. Попробуйте ещё раз.");
      showStatus({ kind: code === "CACHE_CANCELLED" ? "info" : "error", text, detail: model.label }, 8000);
    } finally {
      try {
        onModelsChanged(await invoke<ModelInfo[]>("list_models"));
      } catch {
        showStatus({ kind: "error", text: t("Не удалось обновить список моделей.") }, 8000);
      }
    }
  }

  async function deleteModel(model: ModelInfo) {
    setPendingDelete(null);
    setDeleting((current) => (current.includes(model.id) ? current : [...current, model.id]));
    try {
      await invoke("delete_model", { model: model.id });
      const next = await invoke<ModelInfo[]>("list_models");
      onModelsChanged(next);
      showStatus({ kind: "ok", text: t("Модель удалена: {p0}", { p0: model.label }) }, 7000);
    } catch (error) {
      showStatus({ kind: "error", text: t("Не удалось удалить модель: {p0}", { p0: error instanceof Error ? error.message : String(error) }) }, 9000);
    } finally {
      setDeleting((current) => current.filter((id) => id !== model.id));
    }
  }

  /**
   * Cancelling a download.
   *
   * The toast is not closed: the command does not return instantly, and a
   * vanished toast would look like "it cancelled" while bytes are still in
   * flight. `startDownload` will show the outcome itself once it has an answer.
   */
  async function cancelDownload(modelId: string) {
    cancelRequested.current.add(modelId);
    setStatus((current) => current ? { ...current, text: t("Отменяю…"), cancelModel: undefined } : current);
    try {
      await tauriInvoke("cancel_model_download", { model: modelId });
    } catch (error) {
      console.warn("cancel_model_download failed:", error);
    }
  }

  async function startDownload(model: ModelInfo, source: "onboarding" | "catalog" = "catalog") {
    // A second download of the same model would write the same `*.part`; the
    // backend rejects it too, but explaining to the user an error we allowed
    // ourselves is a poor way of not allowing it.
    if (inFlight.current.has(model.id) || sharedDownloads.includes(model.id)) return;
    inFlight.current.add(model.id);
    setSharedDownload(model.id, true);
    cancelRequested.current.delete(model.id);
    setDownloading((current) => (current.includes(model.id) ? current : [...current, model.id]));
    showStatus({ kind: "loading", text: t("Скачиваю {p0}", { p0: model.label }), detail: model.size, progress: null, cancelModel: model.id });
    try {
      // `null` means cancelled: the user got exactly what they asked for, and
      // that is not an error.
      const outcome = await tauriInvoke<unknown>("download_model", source === "onboarding" ? { model: model.id, source } : { model: model.id });
      if (outcome == null) {
        showStatus({ kind: "info", text: t("Загрузка отменена"), detail: model.label }, 5000);
        return;
      }
      const next = await invoke<ModelInfo[]>("list_models");
      onModelsChanged(next);
      // Downloaded means they wanted to use it: we switch to it right away.
      try {
        await loadThenPersistModel(
          model.id,
          latest.current.value,
          (modelId) => tauriInvoke("set_model", { model: modelId }),
          persistWithLanguageRule(model),
        );
        showStatus({ kind: "ok", text: t("Модель скачана и активна: {p0}", { p0: model.label }), progress: 100 }, 7000);
      } catch (e) {
        console.warn("auto-load after download failed:", e);
        showStatus({ kind: "error", text: t("Модель скачана, но не удалось активировать: {p0}", { p0: e instanceof Error ? e.message : String(e) }) }, 9000);
      }
    } catch (e) {
      console.error("download_model failed:", e);
      showStatus({ kind: "error", text: t("Не удалось скачать модель: {p0}", { p0: e instanceof Error ? e.message : String(e) }) }, 9000);
    } finally {
      inFlight.current.delete(model.id);
      setSharedDownload(model.id, false);
      cancelRequested.current.delete(model.id);
      setDownloading((current) => current.filter((id) => id !== model.id));
    }
  }

  return {
    status,
    dismissStatus,
    deleting,
    downloading,
    /** Downloads in flight from any section of the window, this one included. */
    activeDownloads,
    /** Whether this model's card is busy with an operation of its own. */
    isBusy: (id: string) => downloading.includes(id) || activeDownloads.includes(id) || deleting.includes(id),
    pendingDownload,
    pendingDelete,
    pendingCache,
    setPendingCache,
    requestCache,
    changeCache,
    setPendingDownload,
    setPendingDelete,
    selectModel,
    requestSelect,
    pendingSelect,
    setPendingSelect,
    cancelDownload,
    requestDownload,
    requestDelete,
    deleteModel,
    startDownload,
  };
}

export type ModelActions = ReturnType<typeof useModelActions>;

/**
 * The progress toast and both confirmations. Rendered through a portal, so the
 * caller does not care where in the markup it places this.
 */
export function ModelActionOverlays({ actions }: { actions: ModelActions }) {
  const { pendingCache, setPendingCache, changeCache } = actions;
  const cache = pendingCache?.load_cache;
  const prepare = cache?.state === "absent";
  const cacheTitle = prepare ? t("Подготовить кэш") : t("Удалить кэш");
  const { status, dismissStatus, cancelDownload, pendingDownload, pendingDelete, pendingSelect, setPendingDownload, setPendingDelete, setPendingSelect, startDownload, deleteModel, selectModel } = actions;
  return (
    <>
      {status && createPortal((
        <div
          className={`model-download-toast${status.kind === "loading" ? " model-download-toast--progress" : ""}${status.closing ? " model-download-toast--closing" : ""}`}
          role={status.kind === "error" ? "alert" : "status"}
          aria-live="polite"
        >
          <span className={`model-download-toast__icon model-download-toast__icon--${status.kind}`}>
            {status.kind === "loading"
              ? <Icon name="download" size={16}/>
              : <Icon name={status.kind === "ok" ? "check" : "x"} size={15}/>
            }
          </span>
          <span className="model-download-toast__copy">
            <strong>{status.text}</strong>
            {status.detail && <span>{status.detail}</span>}
          </span>
          {/* While a download is running the close button cancels the download
              itself rather than hiding the toast. Both used to stand side by
              side: an «Отменить» button and a close button meaning "let it
              download, just out of my sight". Nobody looked for the second, and
              two similar actions in one corner cost more than they saved. The
              close button's label changes along with its action so cancellation
              is never pressed blindly. */}
          <Hint text={status.cancelModel ? t("Отменить скачивание") : t("Закрыть")}>
            <button
              className="model-download-toast__close"
              type="button"
              onClick={() => { if (status.cancelModel) void cancelDownload(status.cancelModel); else dismissStatus(); }}
              aria-label={status.cancelModel ? t("Отменить скачивание") : t("Закрыть")}
            >
              <Icon name="x" size={13}/>
            </button>
          </Hint>
          {status.kind === "loading" && (
            <span className="model-download-toast__track" role="progressbar" aria-label={status.text} aria-valuemin={0} aria-valuemax={100} aria-valuenow={status.progress ?? undefined}>
              <span
                className={status.progress == null ? "model-download-toast__bar model-download-toast__bar--indeterminate" : "model-download-toast__bar"}
                style={status.progress == null ? undefined : { width: `${status.progress}%` }}
              />
            </span>
          )}
        </div>
      ), document.body)}
      {pendingCache && cache && createPortal((
        <div className="modal-overlay" onMouseDown={(event) => { if (event.target === event.currentTarget) setPendingCache(null); }}>
          <div className="modal modal--ask" role="dialog" aria-modal="true" aria-label={cacheTitle}>
            <div className="modal__head"><h2>{cacheTitle}</h2></div>
            <div className="modal__body">
              <p>{prepare
                ? t("Для ускорения загрузки «{p0}» Sotto создаст локальный кэш. Он займёт около {p1} на диске и начнёт работать при следующей загрузке модели.", { p0: pendingCache.label, p1: formatFileSize(cache.bytes) })
                : t("Удалить кэш «{p0}» ({p1})? Сама модель останется на диске.", { p0: pendingCache.label, p1: formatFileSize(cache.bytes) })}</p>
              {cache.insufficient && <p role="alert">{t("Не хватает места")}</p>}
              {cache.state === "invalid" && <p>{t("Sotto использует оригинал. После удаления можно подготовить кэш заново.")}</p>}
            </div>
            <div className="modal__foot">
              <button className="btn btn--primary" type="button" disabled={cache.insufficient}
                onClick={() => void changeCache(pendingCache, prepare ? "prepare" : "remove")}>{cacheTitle}</button>
              <button className="btn btn--ghost" type="button" autoFocus onClick={() => setPendingCache(null)}>{t("Отмена")}</button>
            </div>
          </div>
        </div>
      ), document.body)}
      {/* None of these questions carries a close cross: «Отмена» beside
          the confirming button is the same answer, and two controls for one
          answer is a choice without a difference. */}
      {pendingDownload && createPortal((
        <div className="modal-overlay" onMouseDown={(event) => { if (event.target === event.currentTarget) setPendingDownload(null); }}>
          <div className="modal" role="dialog" aria-modal="true" aria-label={t("Скачать модель?")} style={{ width: "min(420px, 100%)" }}>
            <div className="modal__head">
              <h2>{t("Скачать модель?")}</h2>
            </div>
            <div className="modal__body">
              <p style={{ margin: 0, font: "400 13px/1.5 var(--font-sans)", color: "var(--ink-mute)" }}>
                {t("Модель «{p0}» ещё не скачана — это {p1}. После загрузки она включится автоматически.", { p0: pendingDownload.label, p1: pendingDownload.size })}
              </p>
            </div>
            <div className="modal__foot">
              <button
                className="btn btn--primary"
                type="button"
                autoFocus
                onClick={() => { const model = pendingDownload; setPendingDownload(null); void startDownload(model); }}
              >
                <Icon name="download" size={12}/>{t("Скачать")}
              </button>
              <button className="btn btn--ghost" type="button" onClick={() => setPendingDownload(null)}>{t("Отмена")}</button>
            </div>
          </div>
        </div>
      ), document.body)}
      {pendingSelect && createPortal((
        <div className="modal-overlay" onMouseDown={(event) => { if (event.target === event.currentTarget) setPendingSelect(null); }}>
          <div className="modal" role="dialog" aria-modal="true" aria-label={t("Переключить модель?")} style={{ width: "min(320px, 100%)" }}>
            <div className="modal__head">
              <h2>{t("Переключить модель?")}</h2>
            </div>
            <div className="modal__foot">
              <button className="btn btn--primary" type="button" autoFocus onClick={() => void selectModel(pendingSelect)}>
                <Icon name="check" size={12}/>{t("Выбрать")}
              </button>
              <button className="btn btn--ghost" type="button" onClick={() => setPendingSelect(null)}>{t("Отмена")}</button>
            </div>
          </div>
        </div>
      ), document.body)}
      {pendingDelete && createPortal((
        <div className="modal-overlay" onMouseDown={(event) => { if (event.target === event.currentTarget) setPendingDelete(null); }}>
          <div className="modal" role="dialog" aria-modal="true" aria-label={t("Удалить модель?")} style={{ width: "min(420px, 100%)" }}>
            <div className="modal__head">
              <h2>{t("Удалить модель?")}</h2>
            </div>
            <div className="modal__body">
              {/* A user's own file and a downloaded one are deleted the same
                  way, but the consequences differ: a catalog model the app will
                  bring back itself, a foreign file never. That conversation
                  happens here, before the deletion. */}
              <p style={{ margin: 0, font: "400 13px/1.5 var(--font-sans)", color: pendingDelete.local ? "var(--warn)" : "var(--ink-mute)" }}>
                {pendingDelete.local
                  ? t("Файл «{p0}» ({p1}) будет удалён с диска навсегда. Это ваш файл: скачать его заново приложение не сможет.", { p0: pendingDelete.label, p1: pendingDelete.size })
                  : t("Файл модели «{p0}» ({p1}) будет удалён с диска. Для повторного использования его придётся скачать заново.", { p0: pendingDelete.label, p1: pendingDelete.size })}
              </p>
              {pendingDelete.loaded && (
                <p style={{ margin: 0, font: "400 13px/1.5 var(--font-sans)", color: "var(--warn)" }}>
                  {t("Эта модель сейчас загружена. Она будет выгружена из памяти, и распознавание перестанет работать, пока вы не выберете или не скачаете другую модель.")}
                </p>
              )}
            </div>
            <div className="modal__foot">
              <button className="btn btn--primary" type="button" autoFocus onClick={() => void deleteModel(pendingDelete)}>
                <Icon name="trash" size={12}/>{t("Удалить")}
              </button>
              <button className="btn btn--ghost" type="button" onClick={() => setPendingDelete(null)}>{t("Отмена")}</button>
            </div>
          </div>
        </div>
      ), document.body)}
    </>
  );
}
