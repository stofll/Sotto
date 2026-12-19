import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { subscribe } from "../bridge";
import { trackUiEvent, type HistoryCopyVariant } from "../bridge/telemetry";
import { isWindowShown, subscribeWindowActivity } from "../bridge/windowActivity";
import {
    applyHistoryAiProcessing,
    clearHistory,
    deleteHistoryEntry,
    listHistory,
    historyRecording,
    previewHistoryAiProcessing,
} from "../bridge/stats";
import { Card, PageHeader, Segmented } from "../components/Shell";
import { Icon } from "../components/Icon";
import { Hint } from "../components/Hint";
import { confirmDestructive } from "../components/ConfirmDialog";
import { CustomSelect } from "../components/CustomSelect";
import { DiffBlock } from "../components/DiffBlock";
import { aiSkipLabel, aiStatusKind, aiStatusText, defaultStage, formatSeconds, TranscriptStages, TranscriptStats, type TextStage } from "./transcriptStages";
import type { ConfigResult, HistoryAiPreview, HistoryEntry } from "../bridge/types";
import { effectiveSystemPrompt } from "./aiShared";
import { localeTag, t, tPlural } from "../i18n";
import { formatPlayerTime, useRecordingPlayer, type PlayerState } from "./historyPlayer";

type AiConfig = ConfigResult["ai_processing"];
type AiProfile = NonNullable<AiConfig["profiles"]>[number];
type ViewMode = "cards" | "list";
type StatusFilter = "all" | "processed" | "fallback" | "skipped";
type DateFilter = "all" | "today" | "week";

function formatTime(unix: number): string {
  const date = new Date(unix * 1000);
  const now = new Date();
  const sameDay = date.toDateString() === now.toDateString();
  const time = date.toLocaleTimeString(localeTag(), { hour: "2-digit", minute: "2-digit" });
  if (sameDay) return time;
  return `${date.toLocaleDateString(localeTag(), { day: "2-digit", month: "short" })} · ${time}`;
}

function aiProfileLabel(entry: HistoryEntry): string | null {
  const ai = entry.ai_processing;
  if (!ai) return null;
  if (ai.profile_name) return ai.profile_name;
  const parts = [ai.provider, ai.model].filter(Boolean);
  return parts.length ? parts.join(" / ") : null;
}

function transcriptionModelLabel(entry: HistoryEntry): string {
  const model = entry.transcription_model?.trim();
  return model || t("модель не сохранена");
}

function dayBucketLabel(unix: number, locale: string): string {
  const date = new Date(unix * 1000);
  const now = new Date();
  const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diffDays = Math.round((startOfDay(now) - startOfDay(date)) / 86_400_000);
  if (diffDays === 0) return t("Сегодня");
  if (diffDays === 1) return t("Вчера");
  if (diffDays < 7) return date.toLocaleDateString(locale, { weekday: "long" });
  return date.toLocaleDateString(locale, { day: "2-digit", month: "long", year: date.getFullYear() === now.getFullYear() ? undefined : "numeric" });
}

/** Above an answer a check turned down. In a long text the check judged one
 *  of its parts; the others may have been kept or failed for another reason. */
function variantNote(reason: string | undefined, inParts: boolean): string {
  if (!reason) return t("Проверка отклонила часть ответа. Сравните и замените текст, если вариант верный.");
  return inParts
    ? t("Проверка отклонила часть ответа: {p0}. Сравните и замените текст, если вариант верный.", { p0: aiSkipLabel(reason) })
    : t("Проверка отклонила ответ: {p0}. Сравните и замените текст, если вариант верный.", { p0: aiSkipLabel(reason) });
}

function aiStatusColor(entry: HistoryEntry): string {
  const ai = entry.ai_processing;
  if (ai?.attempted && ai.used) return "var(--ok)";
  if (ai?.attempted && ai.fallback) return "var(--err)";
  return "var(--ink-mute)";
}

function aiTargetText(ai: Pick<AiConfig, "provider" | "model"> | HistoryEntry["ai_processing"] | null | undefined): string {
  const provider = ai?.provider?.trim();
  const model = ai?.model?.trim();
  return [provider, model].filter(Boolean).join(" / ") || t("провайдер не выбран");
}

function processingStatsText(entry: HistoryEntry): string {
  const stats = entry.processing_stats;
  const audioSeconds = stats?.audio_seconds ?? entry.ai_processing?.audio_duration_seconds;
  const parts = [
    [t("Аудио"), audioSeconds],
    ["STT", stats?.whisper_seconds],
    [t("Формат"), stats?.format_seconds],
    ["LLM", stats?.llm_seconds],
    [t("Всего"), stats?.total_seconds],
  ] as const;
  const timing = parts
    .filter(([, value]) => typeof value === "number" && Number.isFinite(value))
    .map(([label, value]) => `${label} ${formatSeconds(value)}`)
    .join(" · ");
  const replacements = stats?.replacement_stats?.total;
  return typeof replacements === "number" && replacements > 0 ? t("{p0} · Замен {p1}", { p0: timing, p1: replacements }) : timing;
}

/** The prompt the chosen profile runs on, resolved here because the presets
 *  are the frontend's: a profile that never edited its own carries an empty
 *  `system_prompt` and means «my `prompt_preset`» by it. Rust inherits the
 *  dictation prompt for an empty one, which is the right answer only when no
 *  profile was chosen at all. */
export function reprocessPrompt(aiConfig: AiConfig | null, profileId: string): string | undefined {
  const profile = (aiConfig?.profiles ?? []).find((item) => item.id === profileId);
  return profile ? effectiveSystemPrompt(profile) : undefined;
}

/** The text a manual run is fed: the local-processing result if there is one,
 *  otherwise whatever the row currently shows. Same fallback as the Rust side.
 *  A successful earlier run is not a reason to refuse — «прогнать другим
 *  профилем» is the most common thing to want from a processed entry. */
function reprocessSource(entry: HistoryEntry): string {
  return (entry.formatted_text || entry.text || "").trim();
}

async function copyToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {/* fall through */}
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

function entryHasDetails(entry: HistoryEntry): boolean {
  // Any stored stage opens the stage switcher.
  if (entry.raw_text || entry.formatted_text || entry.ai_processing?.rejected_text) return true;
  if (entry.ai_processing?.provider_error) return true;
  if (processingStatsText(entry)) return true;
  return false;
}

export const HISTORY_PAGE_SIZE = 50;

/** Page buttons to show: the first, the last and the neighbours of the
 *  current one, with a gap marker where pages are skipped. Zero-based. */
export function pagerItems(page: number, pageCount: number): Array<number | "gap"> {
  const items: Array<number | "gap"> = [];
  const visible = [...new Set([0, page - 1, page, page + 1, pageCount - 1])]
    .filter((index) => index >= 0 && index < pageCount).sort((a, b) => a - b);
  for (const index of visible) {
    const previous = items[items.length - 1];
    if (typeof previous === "number" && index > previous + 1) items.push("gap");
    items.push(index);
  }
  return items;
}

function groupByDay(entries: HistoryEntry[], locale: string): Array<{ key: string; label: string; entries: HistoryEntry[] }> {
  const groups: Array<{ key: string; label: string; entries: HistoryEntry[] }> = [];
  for (const entry of entries) {
    const d = new Date(entry.timestamp * 1000);
    const key = `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;
    let bucket = groups.find((g) => g.key === key);
    if (!bucket) {
      bucket = { key, label: dayBucketLabel(entry.timestamp, locale), entries: [] };
      groups.push(bucket);
    }
    bucket.entries.push(entry);
  }
  return groups;
}

/** The caption under the heading: what exactly is kept right now. 0 means no
 *  limit. */
function describeRetention(maxAgeSeconds: number, maxEntries: number): string {
  const parts: string[] = [];
  if (maxAgeSeconds > 0) {
    const days = Math.round(maxAgeSeconds / 86400);
    // Under a day the count is in hours after all, otherwise it reads "0 days".
    parts.push(days >= 1
      ? tPlural(days, ["{count} день", "{count} дня", "{count} дней"])
      : t("{p0} ч", { p0: Math.round(maxAgeSeconds / 3600) }));
  }
  if (maxEntries > 0) parts.push(tPlural(maxEntries, ["{count} запись", "{count} записи", "{count} записей"]));
  if (parts.length === 0) return t("Хранится без ограничений");
  return t("Хранится {p0}", { p0: parts.join(t(", не больше ")) });
}

export function HistoryPage({ focus = null, config = null }: { focus?: { id: number; seq: number } | null; config?: ConfigResult | null } = {}) {
  const [entries, setEntries] = useState<HistoryEntry[]>([]);
  // Matches RetentionPolicy::default in src-tauri/src/history.rs.
  const [maxAgeSeconds, setMaxAgeSeconds] = useState(30 * 24 * 3600);
  const [maxEntries, setMaxEntries] = useState(1000);
  const [loading, setLoading] = useState(true);
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [totalCount, setTotalCount] = useState(0);
  const [filteredCount, setFilteredCount] = useState(0);
  const [copiedId, setCopiedId] = useState<number | null>(null);
  const [copiedBlockKey, setCopiedBlockKey] = useState<string | null>(null);
  const [expandedBlockKeys, setExpandedBlockKeys] = useState<Set<string>>(() => new Set());
  const [expandedDetailIds, setExpandedDetailIds] = useState<Set<number>>(() => new Set());
  // Manual LLM processing: one panel at a time, and everything it produced
  // lives here until it is either stored or dropped.
  const [reprocessId, setReprocessId] = useState<number | null>(null);
  const [reprocessProfileId, setReprocessProfileId] = useState<string>("");
  const [reprocessRunning, setReprocessRunning] = useState(false);
  const [reprocessApplying, setReprocessApplying] = useState(false);
  const [reprocessPreview, setReprocessPreview] = useState<HistoryAiPreview | null>(null);
  const [reprocessError, setReprocessError] = useState<string | null>(null);
  // Which run the panel is waiting for. A ref rather than state: it is read
  // inside an awaited closure, where a state variable would still hold the
  // value it had when the request left.
  const reprocessRunRef = useRef(0);
  const [variantApplyingId, setVariantApplyingId] = useState<number | null>(null);
  const currentAiConfig = config?.ai_processing ?? null;
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [viewMode, setViewMode] = useState<ViewMode>("cards");
  const [groupedByDay, setGroupedByDay] = useState<boolean>(true);
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState("");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [dateFilter, setDateFilter] = useState<DateFilter>("all");
  const [page, setPage] = useState(0);
  const [displayPage, setDisplayPage] = useState(0);
  const pageTopRef = useRef<HTMLDivElement>(null);

  const [selectedIds, setSelectedIds] = useState<Set<number>>(() => new Set());
  const [openMenuId, setOpenMenuId] = useState<number | null>(null);
  const [freshIds, setFreshIds] = useState<Set<number>>(() => new Set());

  const seenIdsRef = useRef<Set<number>>(new Set());
  const seenContextRef = useRef("");
  const refreshGeneration = useRef(0);
  const refreshRef = useRef<() => Promise<void>>(async () => {});
  const historyMounted = useRef(false);
  const knownIdsRef = useRef<number[]>([]);
  const [missingIds, setMissingIds] = useState<Set<number>>(() => new Set());
  const handledFocus = useRef(0);
  const scrolledFocus = useRef(0);

  useEffect(() => {
    const timer = window.setTimeout(() => setSearch(query.trim()), 180);
    return () => window.clearTimeout(timer);
  }, [query]);

  useEffect(() => {
    if (!focus || focus.seq === handledFocus.current) return;
    setQuery("");
    setSearch("");
    setStatusFilter("all");
    setDateFilter("all");
    setPage(0);
  }, [focus]);

  const reportPlaybackError = useCallback((message: string) => {
    setError(t("Не удалось воспроизвести запись: {p0}", { p0: message }));
  }, []);
  const player = useRecordingPlayer(historyRecording, reportPlaybackError);
  const playingId = player.state?.id;
  const stopPlayer = player.stop;
  knownIdsRef.current = [...new Set([...selectedIds, ...(playingId === undefined ? [] : [playingId]), ...(reprocessId === null ? [] : [reprocessId])])];

  const refresh = useCallback(async () => {
    if (!historyMounted.current) return;
    const generation = ++refreshGeneration.current;
    const knownIds = knownIdsRef.current;
    const pendingFocus = focus && focus.seq !== handledFocus.current ? focus : null;
    // Preserve the existing rolling 24-hour / seven-day filters. The browser
    // sends an epoch boundary; the database never interprets local date text.
    const since = dateFilter === "today" ? Date.now() / 1000 - 24 * 3600
      : dateFilter === "week" ? Date.now() / 1000 - 7 * 24 * 3600 : undefined;
    setLoading(true);
    try {
      const result = await listHistory({
        page: pendingFocus ? 0 : page, page_size: HISTORY_PAGE_SIZE,
        query: pendingFocus ? "" : search, status: pendingFocus ? "all" : statusFilter,
        since: pendingFocus ? undefined : since, focus_id: pendingFocus?.id,
        known_ids: knownIds,
      });
      if (generation !== refreshGeneration.current) return;
      const nextEntries = result.entries;
      setEntries(nextEntries);
      setMaxAgeSeconds(result.max_age_seconds);
      setMaxEntries(result.max_entries);
      setTotalCount(result.total_count);
      setFilteredCount(result.filtered_count);
      setDisplayPage(result.page);
      if (pendingFocus) handledFocus.current = pendingFocus.seq;
      setPage(result.page);
      setLoaded(true);
      setLoadError(null);
      const retained = new Set(result.known_ids);
      setMissingIds(new Set(knownIds.filter((id) => !retained.has(id))));

      const currentIds = new Set(nextEntries.map((e) => e.id));
      const context = JSON.stringify([pendingFocus ? "" : search, pendingFocus ? "all" : statusFilter, pendingFocus ? "all" : dateFilter, result.page]);
      // Paging into older rows is not a new dictation. Animate new arrivals
      // only on the same first page, where the newest entries are visible.
      if (result.page === 0 && seenContextRef.current === context) {
        const fresh = [...currentIds].filter((id) => !seenIdsRef.current.has(id));
        if (fresh.length) {
          setFreshIds((prev) => {
            const next = new Set(prev);
            for (const id of fresh) next.add(id);
            return next;
          });
          window.setTimeout(() => {
            setFreshIds((prev) => {
              if (prev.size === 0) return prev;
              const next = new Set(prev);
              for (const id of fresh) next.delete(id);
              return next;
            });
          }, 4500);
        }
      }
      seenContextRef.current = context;
      seenIdsRef.current = currentIds;
    } catch (e) {
      if (generation === refreshGeneration.current) setLoadError(e instanceof Error ? e.message : String(e));
    } finally {
      if (generation === refreshGeneration.current) setLoading(false);
    }
  }, [dateFilter, focus, page, search, statusFilter]);
  refreshRef.current = refresh;

  useEffect(() => {
    const generation = refreshGeneration;
    historyMounted.current = true;
    let disposed = false;
    void refresh();
    // A window hidden in the tray stays mounted: it reloads once it is back
    // rather than after every dictation.
    let stale = false;
    const unlisten = subscribe<unknown>("history-updated", () => {
      void isWindowShown().then((shown) => {
        if (disposed) return;
        stale = !shown;
        if (shown) void refresh();
      });
    });
    const stopActivity = subscribeWindowActivity((active) => {
      if (!active || !stale) return;
      stale = false;
      void refresh();
    });
    // No polling: entries that aged out while the window sat hidden in the
    // tray drop off when it is shown again.
    const onVisible = () => { if (document.visibilityState === "visible") void refresh(); };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      disposed = true;
      historyMounted.current = false;
      generation.current++;
      unlisten();
      stopActivity();
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [refresh]);

  // Close any open actions menu when clicking outside.
  useEffect(() => {
    if (openMenuId === null) return;
    function onDocClick(ev: MouseEvent) {
      const target = ev.target as HTMLElement | null;
      if (target?.closest?.("[data-menu-root]")) return;
      setOpenMenuId(null);
    }
    document.addEventListener("mousedown", onDocClick);
    return () => document.removeEventListener("mousedown", onDocClick);
  }, [openMenuId]);

  // Off-page selections and playback remain valid. The backend checks these
  // ids against retention separately from the current page/search filters.
  useEffect(() => {
    setSelectedIds((prev) => {
      let changed = false;
      const next = new Set<number>();
      for (const id of prev) {
        if (missingIds.has(id)) changed = true;
        else next.add(id);
      }
      return changed ? next : prev;
    });
    if (reprocessId !== null && missingIds.has(reprocessId)) setReprocessTarget(null);
    if (playingId !== undefined && missingIds.has(playingId)) stopPlayer();
  }, [missingIds, reprocessId, playingId, stopPlayer]);

  // «Открыть в истории» from the overlay's late-answer note: once the entry is
  // loaded, open what the LLM changed and bring it into view — once per request.
  useEffect(() => {
    if (!focus || focus.seq !== handledFocus.current || focus.seq === scrolledFocus.current) return;
    if (!entries.some((entry) => entry.id === focus.id)) return;
    scrolledFocus.current = focus.seq;
    setExpandedDetailIds((current) => new Set(current).add(focus.id));
    requestAnimationFrame(() => {
      document.getElementById(`history-entry-${focus.id}`)?.scrollIntoView({ block: "center" });
    });
  }, [focus, entries]);

  function flashNotice(text: string) {
    setNotice(text);
    window.setTimeout(() => setNotice((current) => current === text ? null : current), 2200);
  }

  async function handleCopy(entry: HistoryEntry) {
    const ok = await copyToClipboard(entry.text);
    if (ok) {
      trackUiEvent({ type: "history_copied", variant: "final" });
      setCopiedId(entry.id);
      window.setTimeout(() => setCopiedId((current) => current === entry.id ? null : current), 1400);
    } else {
      setError(t("Не удалось скопировать. Скопируйте текст вручную."));
    }
  }

  async function handleCopyBlock(key: string, text: string) {
    const ok = await copyToClipboard(text);
    if (ok) {
      const suffix = key.split(":").pop();
      const variant: HistoryCopyVariant | null =
        suffix === "raw" || suffix === "formatted" || suffix === "final" || suffix === "rejected"
          ? suffix
          : suffix === "llm"
            ? "final"
            : null;
      if (variant) trackUiEvent({ type: "history_copied", variant });
      setCopiedBlockKey(key);
      window.setTimeout(() => setCopiedBlockKey((current) => current === key ? null : current), 1400);
    } else {
      setError(t("Не удалось скопировать. Скопируйте текст вручную."));
    }
  }

  function toggleBlock(key: string) {
    setExpandedBlockKeys((current) => {
      const next = new Set(current);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }

  function toggleDetails(id: number) {
    setExpandedDetailIds((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function toggleSelected(id: number) {
    setSelectedIds((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function selectVisible(ids: number[]) {
    setSelectedIds((current) => {
      const next = new Set(current);
      for (const id of ids) next.add(id);
      return next;
    });
  }

  function clearSelection() {
    setSelectedIds(new Set());
  }

  async function handleDelete(entry: HistoryEntry) {
    if (!await confirmDestructive(t("Удалить эту запись? Это действие нельзя отменить."))) return;
    try {
      await deleteHistoryEntry(entry.id);
      refreshGeneration.current++;
      setEntries((current) => current.filter((e) => e.id !== entry.id));
      await refreshRef.current();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleBulkDelete() {
    const ids = Array.from(selectedIds);
    if (!ids.length) return;
    if (!await confirmDestructive(t("Удалить выбранные записи ({p0})? Это действие нельзя отменить.", { p0: ids.length }))) return;
    // `allSettled`, not `all`: a single rejection used to skip the merge
    // entirely, leaving every row that *was* deleted on screen until the next
    // reload — the list then disagreed with the database about what exists.
    const results = await Promise.allSettled(ids.map((id) => deleteHistoryEntry(id)));
    refreshGeneration.current++;
    const gone = new Set(ids.filter((_, index) => results[index].status === "fulfilled"));
    setEntries((current) => current.filter((e) => !gone.has(e.id)));
    setSelectedIds((current) => new Set(Array.from(current).filter((id) => !gone.has(id))));
    const failed = results.find((result) => result.status === "rejected");
    if (failed) {
      const reason = (failed as PromiseRejectedResult).reason;
      setError(reason instanceof Error ? reason.message : String(reason));
    }
    await refreshRef.current();
  }

  async function handleBulkCopy() {
    const ids = [...selectedIds];
    if (!ids.length) return;
    try {
      // Selected entries can be on other pages. Fetch their actual retained
      // rows only for this explicit action, still in bounded IPC responses.
      // Partition ids instead of using offsets: a deletion between replies
      // must not shift the next batch past an entry that is still retained.
      const copied = new Map<number, HistoryEntry>();
      for (let offset = 0; offset < ids.length; offset += 100) {
        const result = await listHistory({ ids: ids.slice(offset, offset + 100), page: 0, page_size: 100 });
        if (!historyMounted.current) return;
        for (const entry of result.entries) copied.set(entry.id, entry);
      }
      const ordered = [...copied.values()].sort((a, b) => b.timestamp - a.timestamp || b.id - a.id);
      const text = ordered.map((entry) => entry.text).join("\n\n---\n\n");
      const ok = ordered.length === 0 || await copyToClipboard(text);
      if (ok) {
        if (ordered.length > 0) trackUiEvent({ type: "history_copied", variant: "bulk" });
        flashNotice(t("Скопировано записей: {p0}", { p0: ordered.length }));
      }
      else setError(t("Не удалось скопировать."));
      await refreshRef.current();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }

  // The panel opens on the profile the entry was processed with, when that
  // profile still exists, and on the dictation one otherwise. An id no profile
  // answers to is not passed on: Rust refuses an unknown one outright, and
  // `active_profile_id` outlives the list it points into — `DEFAULT_AI` fills
  // it in as «default» on a config that has no profiles at all. Empty means
  // «the flat fields», which is what those configs actually run on.
  function openReprocess(entry: HistoryEntry) {
    const profiles = currentAiConfig?.profiles ?? [];
    const known = (id: string) => (profiles.some((profile) => profile.id === id) ? id : "");
    setReprocessTarget(entry.id);
    setReprocessProfileId(known(entry.ai_processing?.profile_id ?? "") || known(currentAiConfig?.active_profile_id ?? ""));
  }

  function closeReprocess() {
    setReprocessTarget(null);
  }

  /// Choosing another profile throws the preview away. It describes the run of
  /// the profile that produced it, and the picker above it would already be
  /// naming a different one — «Заменить текст» would then store A's answer
  /// while the panel said B. A run in flight goes with it, for the same reason.
  function chooseReprocessProfile(id: string) {
    reprocessRunRef.current += 1;
    setReprocessProfileId(id);
    setReprocessPreview(null);
    setReprocessError(null);
    setReprocessRunning(false);
  }

  /// Opening, closing and switching panels all invalidate whatever is in
  /// flight: a run belongs to the panel it was started from, and its answer
  /// arrives seconds later, by which time that panel may be showing another
  /// entry. Applying a preview that outlived its panel would write one entry's
  /// LLM output onto a different row.
  function setReprocessTarget(id: number | null) {
    reprocessRunRef.current += 1;
    setReprocessId(id);
    setReprocessPreview(null);
    setReprocessError(null);
    setReprocessRunning(false);
    setReprocessApplying(false);
  }

  async function runReprocess(entry: HistoryEntry) {
    const run = ++reprocessRunRef.current;
    const current = () => reprocessRunRef.current === run;
    setReprocessRunning(true);
    setReprocessError(null);
    setReprocessPreview(null);
    try {
      const preview = await previewHistoryAiProcessing(
        entry.id,
        reprocessProfileId || undefined,
        reprocessProfileId ? reprocessPrompt(currentAiConfig, reprocessProfileId) : undefined,
      );
      if (!current()) return;
      // An answer a check turned down is offered too, with the reason.
      if (preview.ok || preview.rejected_text) {
        setReprocessPreview(preview);
        return;
      }
      // A refusal stays in the panel and nothing is written: the row keeps
      // describing the last run that actually produced text.
      const failure = preview.reason
        ? t("LLM не вернула текст: {p0}", { p0: aiSkipLabel(preview.reason) })
        : t("LLM не вернула текст.");
      setReprocessError(preview.detail ? `${failure} (${preview.detail})` : failure);
    } catch (e) {
      if (!current()) return;
      setReprocessError(e instanceof Error ? e.message : String(e));
    } finally {
      if (current()) setReprocessRunning(false);
    }
  }

  async function applyReprocess(entry: HistoryEntry) {
    const preview = reprocessPreview;
    if (!preview) return;
    // The row is merged either way — the write has happened, and the entry it
    // happened to is the one this call captured. Only the panel's own state is
    // conditional: by the time the answer comes back it may be somebody else's
    // panel, and closing it would take away a preview nobody had ruled on.
    const run = reprocessRunRef.current;
    const stillOpen = () => reprocessRunRef.current === run;
    setReprocessApplying(true);
    setReprocessError(null);
    try {
      const text = preview.ok ? preview.text : preview.rejected_text ?? "";
      const result = await applyHistoryAiProcessing(entry.id, text, preview.ai_json, preview.stats_json);
      const updated = result.entry;
      if (!result.updated || !updated) {
        if (stillOpen()) setReprocessError(t("Не удалось сохранить результат."));
        return;
      }
      setEntries((current) => current.map((item) => item.id === updated.id ? updated : item));
      refreshGeneration.current++;
      void refreshRef.current();
      if (stillOpen()) closeReprocess();
      flashNotice(t("Текст заменен результатом LLM"));
      // The closing panel takes its diff, often several screens of it, out
      // from under the reader, and the notice pushes the list down: without
      // this the view lands on whichever entries slid into place.
      requestAnimationFrame(() => {
        document.getElementById(`history-entry-${updated.id}`)?.scrollIntoView({ block: "nearest" });
      });
    } catch (e) {
      if (stillOpen()) setReprocessError(e instanceof Error ? e.message : String(e));
    } finally {
      if (stillOpen()) setReprocessApplying(false);
    }
  }

  // «Заменить текст» under «Вариант LLM». The row's own status goes back with
  // the answer; Rust recognises it as the turned-down one and marks the row
  // processed. The text before stays in «До LLM».
  async function acceptVariant(entry: HistoryEntry) {
    const variant = entry.ai_processing?.rejected_text;
    if (!variant) return;
    setVariantApplyingId(entry.id);
    setError(null);
    try {
      const result = await applyHistoryAiProcessing(
        entry.id,
        variant,
        JSON.stringify(entry.ai_processing),
        JSON.stringify(entry.processing_stats ?? {}),
      );
      const updated = result.entry;
      if (!result.updated || !updated) {
        setError(t("Не удалось сохранить результат."));
        return;
      }
      setEntries((current) => current.map((item) => item.id === updated.id ? updated : item));
      refreshGeneration.current++;
      void refreshRef.current();
      flashNotice(t("Текст заменен вариантом LLM"));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setVariantApplyingId(null);
    }
  }

  async function handleClearAll() {
    if (!await confirmDestructive(t("Очистить всю историю? Это действие нельзя отменить."), t("Очистить"))) return;
    try {
      await clearHistory();
      refreshGeneration.current++;
      setEntries([]);
      clearSelection();
      await refreshRef.current();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }

  const pageCount = Math.max(1, Math.ceil(filteredCount / HISTORY_PAGE_SIZE));
  const locale = localeTag();
  const groups = useMemo(
    () => groupedByDay
      ? groupByDay(entries, locale)
      : (entries.length ? [{ key: "all", label: "", entries }] : []),
    [entries, groupedByDay, locale],
  );

  const filterIsActive = query.trim().length > 0 || statusFilter !== "all" || dateFilter !== "all";
  const retentionText = describeRetention(maxAgeSeconds, maxEntries);
  const subtitle = filterIsActive
    ? t("Показано {p0} из {p1} · {p2}", { p0: filteredCount, p1: totalCount, p2: retentionText })
    : retentionText;

  const visibleIds = useMemo(() => entries.map((e) => e.id), [entries]);
  const allVisibleSelected = visibleIds.length > 0 && visibleIds.every((id) => selectedIds.has(id));

  function resetFilters() {
    setQuery("");
    setSearch("");
    setStatusFilter("all");
    setDateFilter("all");
    setPage(0);
  }

  function goToPage(next: number) {
    setPage(next);
    pageTopRef.current?.scrollIntoView({ block: "start" });
  }

  return (
    <div className="page" ref={pageTopRef}>
      <PageHeader
        title={t("История транскрипций")}
        sub={subtitle}
        actions={
          <>
            <Segmented value={viewMode} onChange={(v) => setViewMode(v as ViewMode)} options={[
              { value: "cards", label: t("Карточки") },
              { value: "list", label: t("Список") },
            ]}/>
            <Hint text={groupedByDay ? t("Выключить группировку по дням") : t("Группировать по дням")}>
              <button className="btn btn--ghost" onClick={() => setGroupedByDay((v) => !v)} aria-pressed={groupedByDay}>
                <Icon name="clock" size={12}/> {groupedByDay ? t("По дням") : t("Без групп")}
              </button>
            </Hint>
            <button className="btn btn--ghost" onClick={() => void handleClearAll()} disabled={totalCount === 0}>
              <Icon name="trash" size={12}/>  {t("Очистить всё")} </button>
          </>
        }
      />
      <div style={{ display: "grid", gap: 12 }}>
        {(loadError || error) && (
          <div role="alert" style={{ padding: "10px 12px", borderRadius: "var(--radius-sm)", background: "var(--err-soft)", border: "1px solid color-mix(in srgb, var(--err) 35%, transparent)", color: "var(--err)", font: "500 12px/1.35 var(--font-sans)" }}>
            {loadError || error}
            {loadError
              ? <button className="btn btn--ghost" style={{ marginLeft: 8, height: 22 }} onClick={() => void refresh()}>{t("Повторить попытку")}</button>
              : <button className="btn btn--ghost" style={{ marginLeft: 8, height: 22 }} onClick={() => setError(null)}><Icon name="x" size={10}/>{t("Скрыть")}</button>}
          </div>
        )}
        {notice && (
          <div role="status" aria-live="polite" style={{ padding: "10px 12px", borderRadius: "var(--radius-sm)", background: "var(--accent-soft-2)", border: "1px solid var(--accent-soft-2)", color: "var(--ink)", font: "500 12px/1.35 var(--font-sans)" }}>{notice}</div>
        )}

        {totalCount > 0 && (
          <FiltersBar
            query={query}
            onQuery={(value) => { setQuery(value); setPage(0); }}
            statusFilter={statusFilter}
            onStatusFilter={(value) => { setStatusFilter(value); setPage(0); }}
            dateFilter={dateFilter}
            onDateFilter={(value) => { setDateFilter(value); setPage(0); }}
            onReset={resetFilters}
            filterIsActive={filterIsActive}
          />
        )}

        {selectedIds.size > 0 && (
          <BulkBar
            count={selectedIds.size}
            totalVisible={visibleIds.length}
            allVisibleSelected={allVisibleSelected}
            onSelectAllVisible={() => selectVisible(visibleIds)}
            onClear={clearSelection}
            onCopy={() => void handleBulkCopy()}
            onDelete={() => void handleBulkDelete()}
          />
        )}

        {(loading || query.trim() !== search) && loaded && <span role="status">{t("Загрузка…")}</span>}
        {loading && !loaded ? (
          <EmptyState icon="clock" title={t("Загружаю…")} hint=""/>
        ) : !loaded ? null : totalCount === 0 ? (
          <EmptyState
            icon="clock"
            title={t("История пуста")}
            hint={t("Здесь появятся последние транскрипции. История хранится на этом компьютере.")}
          />
        ) : filteredCount === 0 ? (
          <EmptyState
            icon="search"
            title={t("Ничего не найдено")}
            hint={t("Попробуйте изменить запрос или сбросить фильтры.")}
          />
        ) : (
          <div aria-busy={loading} style={{ display: "grid", gap: groupedByDay ? 16 : 10 }}>
            {groups.map((group) => (
              <section key={group.key} style={{ display: "grid", gap: 8 }}>
                {group.label && (
                  <div className="flex-row" style={{ gap: 8, padding: "0 4px", margin: "4px 0 2px" }}>
                    <h2 style={{ margin: 0, font: "500 10.5px/1 var(--font-mono)", color: "var(--ink-mute)", textTransform: "uppercase", letterSpacing: "0.08em" }}>{group.label}</h2>
                    <span className="head-count">{group.entries.length}</span>
                  </div>
                )}
                <div style={{ display: "grid", gap: viewMode === "list" ? 4 : 10 }}>
                  {group.entries.map((entry) => (
                    <EntryCard
                      key={entry.id}
                      entry={entry}
                      viewMode={viewMode}
                      selected={selectedIds.has(entry.id)}
                      onToggleSelected={() => toggleSelected(entry.id)}
                      detailsExpanded={expandedDetailIds.has(entry.id)}
                      onToggleDetails={() => toggleDetails(entry.id)}
                      fresh={freshIds.has(entry.id)}
                      copiedId={copiedId}
                      onCopy={() => void handleCopy(entry)}
                      onDelete={() => void handleDelete(entry)}
                      currentAiConfig={currentAiConfig}
                      copiedBlockKey={copiedBlockKey}
                      onCopyBlock={handleCopyBlock}
                      expandedBlockKeys={expandedBlockKeys}
                      onToggleBlock={toggleBlock}
                      reprocessOpen={reprocessId === entry.id}
                      onOpenReprocess={() => openReprocess(entry)}
                      onCloseReprocess={closeReprocess}
                      reprocessProfileId={reprocessProfileId}
                      onReprocessProfileId={chooseReprocessProfile}
                      reprocessRunning={reprocessRunning}
                      reprocessApplying={reprocessApplying}
                      reprocessPreview={reprocessPreview}
                      reprocessError={reprocessError}
                      onRunReprocess={() => void runReprocess(entry)}
                      onApplyReprocess={() => void applyReprocess(entry)}
                      variantApplying={variantApplyingId === entry.id}
                      onAcceptVariant={() => void acceptVariant(entry)}
                      player={player.state?.id === entry.id ? player.state : null}
                      onTogglePlay={() => player.toggle(entry.id)}
                      onSeek={player.seek}
                      menuOpen={openMenuId === entry.id}
                      onToggleMenu={() => setOpenMenuId((current) => current === entry.id ? null : entry.id)}
                    />
                  ))}
                </div>
              </section>
            ))}
            {pageCount > 1 && <HistoryPager page={displayPage} pageCount={pageCount} onPage={goToPage}/>}
          </div>
        )}
      </div>
    </div>
  );
}

function HistoryPager({ page, pageCount, onPage }: { page: number; pageCount: number; onPage: (page: number) => void }) {
  return (
    <nav aria-label={t("Страницы истории")} className="flex-row" style={{ gap: 6, justifyContent: "center", flexWrap: "wrap" }}>
      <Hint asChild text={t("Предыдущая страница")}>
        <button className="btn btn--ghost btn--sm btn--icon" disabled={page === 0} onClick={() => onPage(page - 1)} aria-label={t("Предыдущая страница")}>
          <Icon name="chev-left" size={12}/>
        </button>
      </Hint>
      {pagerItems(page, pageCount).map((item, index) => item === "gap"
        ? <span key={`gap-${index}`} aria-hidden="true" style={{ color: "var(--ink-mute)" }}>…</span>
        : (
          <button
            key={item}
            className={`btn btn--sm ${item === page ? "btn--primary" : "btn--ghost"}`}
            aria-current={item === page ? "page" : undefined}
            aria-label={t("Страница {p0}", { p0: item + 1 })}
            onClick={() => onPage(item)}
          >
            {item + 1}
          </button>
        ))}
      <Hint asChild text={t("Следующая страница")}>
        <button className="btn btn--ghost btn--sm btn--icon" disabled={page === pageCount - 1} onClick={() => onPage(page + 1)} aria-label={t("Следующая страница")}>
          <Icon name="chev-right" size={12}/>
        </button>
      </Hint>
    </nav>
  );
}

function FiltersBar({
  query, onQuery, statusFilter, onStatusFilter, dateFilter, onDateFilter, onReset, filterIsActive,
}: {
  query: string;
  onQuery: (v: string) => void;
  statusFilter: StatusFilter;
  onStatusFilter: (v: StatusFilter) => void;
  dateFilter: DateFilter;
  onDateFilter: (v: DateFilter) => void;
  onReset: () => void;
  filterIsActive: boolean;
}) {
  return (
    <Card pad="rows">
      <div className="flex-row" style={{ gap: 12, flexWrap: "wrap", alignItems: "center" }}>
        <label className="input-search" style={{ flex: "1 1 260px", minWidth: 200 }}>
          <span className="input-search__icon"><Icon name="search" size={13}/></span>
          <input
            className="field"
            type="search"
            value={query}
            onChange={(e) => onQuery(e.target.value)}
            placeholder={t("Поиск по тексту, raw и системному промпту")}
            aria-label={t("Поиск по истории")}
            style={{ width: "100%", height: 30 }}
          />
          {query && (
            <button
              type="button"
              onClick={() => onQuery("")}
              aria-label={t("Очистить поиск")}
              className="btn btn--ghost"
              style={{ position: "absolute", right: 4, top: "50%", transform: "translateY(-50%)", height: 22, padding: "0 6px" }}
            >
              <Icon name="x" size={10}/>
            </button>
          )}
        </label>
        <Segmented
          value={statusFilter}
          onChange={(v) => onStatusFilter(v as StatusFilter)}
          options={[
            { value: "all", label: t("Все") },
            { value: "processed", label: t("Обработано") },
            { value: "fallback", label: t("Сбой LLM") },
            { value: "skipped", label: t("Без LLM") },
          ]}
        />
        <Segmented
          value={dateFilter}
          onChange={(v) => onDateFilter(v as DateFilter)}
          options={[
            { value: "all", label: t("За всё время") },
            { value: "today", label: t("Сегодня") },
            { value: "week", label: t("Неделя") },
          ]}
        />
        {filterIsActive && (
          <Hint text={t("Сбросить фильтры")}>
            <button className="btn btn--ghost" onClick={onReset}><Icon name="x" size={11}/>  {t("Сбросить")}</button>
          </Hint>
        )}
      </div>
    </Card>
  );
}

function BulkBar({ count, totalVisible, allVisibleSelected, onSelectAllVisible, onClear, onCopy, onDelete }: {
  count: number;
  totalVisible: number;
  allVisibleSelected: boolean;
  onSelectAllVisible: () => void;
  onClear: () => void;
  onCopy: () => void;
  onDelete: () => void;
}) {
  return (
    <div
      role="region"
      aria-label={t("Действия с выбранными записями")}
      style={{
        position: "sticky", top: 0, zIndex: 5,
        display: "flex", flexWrap: "wrap", gap: 8, alignItems: "center",
        padding: "8px 12px", borderRadius: "var(--radius-sm)",
        background: "var(--accent-soft-2)", border: "1px solid var(--accent-soft-2)",
        boxShadow: "var(--shadow-card)",
      }}
    >
      <span style={{ font: "600 12px/1 var(--font-sans)", color: "var(--ink)" }}>{t("Выбрано:")} {count}</span>
      {!allVisibleSelected && totalVisible > 0 && (
        <button className="btn btn--ghost" onClick={onSelectAllVisible}><Icon name="check" size={11}/>{t("Выделить видимые ({p0})", { p0: totalVisible })}</button>
      )}
      <button className="btn btn--ghost" onClick={onCopy}><Icon name="copy" size={11}/>{t("Скопировать")}</button>
      <button className="btn btn--ghost" onClick={onDelete}><Icon name="trash" size={11}/>{t("Удалить")}</button>
      <button className="btn btn--ghost" style={{ marginLeft: "auto" }} onClick={onClear}><Icon name="x" size={11}/>{t("Сбросить")}</button>
    </div>
  );
}

function EntryCard(props: {
  entry: HistoryEntry;
  viewMode: ViewMode;
  selected: boolean;
  onToggleSelected: () => void;
  detailsExpanded: boolean;
  onToggleDetails: () => void;
  fresh: boolean;
  copiedId: number | null;
  onCopy: () => void;
  onDelete: () => void;
  currentAiConfig: AiConfig | null;
  copiedBlockKey: string | null;
  onCopyBlock: (key: string, text: string) => void;
  expandedBlockKeys: Set<string>;
  onToggleBlock: (key: string) => void;
  reprocessOpen: boolean;
  onOpenReprocess: () => void;
  onCloseReprocess: () => void;
  reprocessProfileId: string;
  onReprocessProfileId: (id: string) => void;
  reprocessRunning: boolean;
  reprocessApplying: boolean;
  reprocessPreview: HistoryAiPreview | null;
  reprocessError: string | null;
  onRunReprocess: () => void;
  onApplyReprocess: () => void;
  variantApplying: boolean;
  onAcceptVariant: () => void;
  player: PlayerState;
  onTogglePlay: () => void;
  onSeek: (seconds: number) => void;
  menuOpen: boolean;
  onToggleMenu: () => void;
}) {
  const {
    entry, viewMode, selected, onToggleSelected, detailsExpanded, onToggleDetails,
    fresh, copiedId, onCopy, onDelete,
    currentAiConfig,
    copiedBlockKey, onCopyBlock, expandedBlockKeys, onToggleBlock,
    reprocessOpen, onOpenReprocess, onCloseReprocess, reprocessProfileId, onReprocessProfileId,
    reprocessRunning, reprocessApplying, reprocessPreview, reprocessError,
    onRunReprocess, onApplyReprocess, variantApplying, onAcceptVariant, player, onTogglePlay, onSeek, menuOpen, onToggleMenu,
  } = props;

  const compact = viewMode === "list" && !detailsExpanded;
  const [stage, setStage] = useState<TextStage | null>(null);
  const canReprocess = reprocessSource(entry).length > 0;
  const hasDetails = entryHasDetails(entry);
  const rejected = entry.ai_processing?.rejected_text;
  const variant = rejected && rejected !== entry.text ? rejected : null;
  const variantKey = `${entry.id}:variant`;
  const variantOpen = expandedBlockKeys.has(variantKey);
  const aiBadgeColor = aiStatusColor(entry);
  const profileLabel = aiProfileLabel(entry);
  const sttLabel = transcriptionModelLabel(entry);

  const borderStyle = selected
    ? "1px solid var(--accent-soft-2)"
    : fresh ? "1px solid var(--accent-soft-2)" : "1px solid var(--line)";
  const cardBackground = selected
    ? "var(--accent-soft-2)"
    : fresh ? "linear-gradient(180deg, var(--accent-soft-2), var(--bg-2))" : "var(--bg-2)";

  return (
    <article
      id={`history-entry-${entry.id}`}
      data-testid={`history-entry-${entry.id}`}
      style={{
        display: "grid",
        // The actions share the first row with the metadata, so the text and
        // the details below run the full width instead of beside an empty column.
        gridTemplateColumns: "auto minmax(0, 1fr) auto",
        columnGap: 10,
        padding: compact ? "8px 10px" : 12,
        borderRadius: "var(--radius-sm)",
        background: cardBackground,
        border: borderStyle,
        alignItems: "start",
        transition: "background 200ms ease, border-color 200ms ease",
      }}
    >
      <input
        className="checkbox"
        type="checkbox"
        checked={selected}
        onChange={onToggleSelected}
        aria-label={t("Выбрать запись от {p0}", { p0: formatTime(entry.timestamp) })}
        style={{ gridColumn: 1, gridRow: 1, alignSelf: "center" }}
      />
      <div style={{ display: "contents" }}>
        <div style={{ gridColumn: 2, gridRow: 1, alignSelf: "center", display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", minWidth: 0 }}>
          <Hint asChild text={aiStatusText(entry)}><span
            aria-label={aiStatusText(entry)}
            style={{
              width: 8, height: 8, borderRadius: "50%",
              background: aiBadgeColor,
              flexShrink: 0,
              boxShadow: aiStatusKind(entry) === "processed" ? "0 0 0 3px color-mix(in srgb, var(--ok) 18%, transparent)" : undefined,
            }}
          /></Hint>
          <span style={{ font: "500 11px/1 var(--font-mono)", color: "var(--ink-mute)", letterSpacing: "0.04em" }}>{formatTime(entry.timestamp)}</span>
          <span style={{ font: "500 11px/1 var(--font-mono)", color: "var(--ink-mute)" }}>· {t("{p0} симв.", { p0: entry.length.toLocaleString(localeTag()) })}</span>
          <Hint asChild text={t("Модель первичной транскрибации: {p0}", { p0: sttLabel })}><span style={{ font: "500 11px/1 var(--font-mono)", color: "var(--ink-mute)" }}>
            · {t("STT: {p0}", { p0: sttLabel })}
          </span></Hint>
          {profileLabel && (
            <Hint asChild text={aiStatusText(entry)}><span style={{ font: "500 11px/1 var(--font-mono)", color: "var(--ink-mute)" }}>· {t("AI: {p0}", { p0: profileLabel })}</span></Hint>
          )}
          {fresh && <span className="tag" style={{ height: 18, fontSize: 9, background: "var(--accent-soft-2)", borderColor: "var(--accent-soft-2)", color: "var(--ink)" }}>{t("новое")}</span>}
        </div>

        <div style={{ gridColumn: "2 / -1", gridRow: 2, minWidth: 0, marginTop: compact ? 4 : 6 }}>
        {player && <RecordingProgress player={player} onSeek={onSeek}/>}
        {compact ? (
          <Hint text={t("Развернуть")} className="hint-anchor--block">
            <div
              onClick={onToggleDetails}
              style={{ font: "400 13px/1.4 var(--font-sans)", color: "var(--ink)", display: "-webkit-box", WebkitLineClamp: 2, WebkitBoxOrient: "vertical", overflow: "hidden", cursor: "pointer" }}
            >{entry.text}</div>
          </Hint>
        ) : (
          <>
            <div
              style={{ font: "400 13px/1.5 var(--font-sans)", color: "var(--ink)", whiteSpace: "pre-wrap", overflowWrap: "break-word" }}
            >
              {entry.text}
            </div>
            {(hasDetails || canReprocess || !!variant) && (
              <div style={{ marginTop: 10, display: "flex", flexWrap: "wrap", gap: 6 }}>
                {hasDetails && (
                  <button className="btn btn--ghost" onClick={onToggleDetails} aria-expanded={detailsExpanded} style={{ height: 24 }}>
                    <Icon name={detailsExpanded ? "chev-down" : "chev"} size={11} style={{ transform: detailsExpanded ? undefined : "rotate(90deg)" }}/>
                    {detailsExpanded ? t("Скрыть детали") : t("Подробнее")}
                  </button>
                )}
                {variant && (
                  <button className="btn btn--ghost" onClick={() => onToggleBlock(variantKey)} aria-expanded={variantOpen} style={{ height: 24 }}>
                    <Icon name={variantOpen ? "chev-down" : "chev"} size={11} style={{ transform: variantOpen ? undefined : "rotate(90deg)" }}/>
                    {t("Вариант LLM")}
                  </button>
                )}
                {canReprocess && (
                  <button
                    className="btn btn--ghost"
                    onClick={reprocessOpen ? onCloseReprocess : onOpenReprocess}
                    aria-expanded={reprocessOpen}
                    style={{ height: 24 }}
                  >
                    <Icon name="sparkle" size={11}/>{t("Обработать через LLM")}
                  </button>
                )}
              </div>
            )}
            {variant && variantOpen && (
              <div style={{ marginTop: 10, display: "grid", gap: 8 }}>
                <div style={{ font: "400 11.5px/1.4 var(--font-sans)", color: "var(--ink-mute)" }}>
                  {variantNote(entry.ai_processing?.rejected_reason ?? entry.ai_processing?.skipped_reason, !!entry.ai_processing?.parts)}
                </div>
                <DiffBlock before={entry.text} after={variant} title={t("Diff: сейчас → вариант LLM")}/>
                <div>
                  <button className="btn btn--primary" onClick={onAcceptVariant} disabled={variantApplying} aria-busy={variantApplying} style={{ height: 26 }}>
                    {variantApplying ? <span className="mini-spinner" aria-hidden="true"/> : <Icon name="check" size={11}/>}
                    {variantApplying ? t("Сохраняю") : t("Заменить текст")}
                  </button>
                </div>
              </div>
            )}
            {reprocessOpen && (
              <ReprocessPanel
                entry={entry}
                aiConfig={currentAiConfig}
                profileId={reprocessProfileId}
                onProfileId={onReprocessProfileId}
                running={reprocessRunning}
                applying={reprocessApplying}
                preview={reprocessPreview}
                error={reprocessError}
                onRun={onRunReprocess}
                onApply={onApplyReprocess}
              />
            )}
            {detailsExpanded && (
              <div style={{ marginTop: 10, display: "grid", gap: 0 }}>
                <TranscriptStats entry={entry}/>
                {entry.ai_processing?.provider_error && (
                  <HistoryTextBlock
                    title={t("Причина fallback")}
                    text={entry.ai_processing.provider_error}
                    copied={copiedBlockKey === `${entry.id}:provider_error`}
                    onCopy={() => onCopyBlock(`${entry.id}:provider_error`, entry.ai_processing?.provider_error ?? "")}
                  />
                )}
                <TranscriptStages
                  entry={entry}
                  copyKey={`${entry.id}:stage`}
                  stage={stage ?? defaultStage(entry)}
                  onStage={setStage}
                  copiedKey={copiedBlockKey}
                  onCopy={onCopyBlock}
                />
              </div>
            )}
          </>
        )}
        </div>
      </div>

      <div style={{ gridColumn: 3, gridRow: 1, alignSelf: "center", display: "flex", gap: 4, alignItems: "start" }}>
        {entry.has_recording && (
          <Hint text={player?.status === "playing" ? t("Пауза") : t("Прослушать запись")}>
            <button
              className={player ? "btn btn--primary" : "btn btn--ghost"}
              onClick={onTogglePlay}
              aria-label={player?.status === "playing" ? t("Пауза") : t("Прослушать запись")}
              aria-pressed={player?.status === "playing"}
              aria-busy={player?.status === "loading"}
              data-testid={`history-play-${entry.id}`}
              style={{ height: 30, padding: "0 9px" }}
            >
              <Icon name={player?.status === "playing" ? "pause" : "play"} size={15}/>
            </button>
          </Hint>
        )}
        <Hint text={copiedId === entry.id ? t("Скопировано") : t("Скопировать в буфер обмена")}>
          <button
            className={copiedId === entry.id ? "btn btn--primary" : "btn btn--ghost"}
            onClick={onCopy}
            aria-label={t("Скопировать")}
            style={{ height: 30, padding: "0 9px" }}
          >
            <Icon name={copiedId === entry.id ? "check" : "copy"} size={15}/>
          </button>
        </Hint>
        <ActionsMenu
          open={menuOpen}
          onToggle={onToggleMenu}
          actions={[
            { label: t("Удалить"), icon: "trash", onClick: onDelete, danger: true },
          ]}
        />
      </div>
    </article>
  );
}

// A seekable bar above the text of the entry that is playing. Arrow keys move
// by five seconds, so the bar is usable without a mouse.
function RecordingProgress({ player, onSeek }: { player: NonNullable<PlayerState>; onSeek: (seconds: number) => void }) {
  const { position, duration } = player;
  const percent = duration > 0 ? Math.min(100, (position / duration) * 100) : 0;
  return (
    <div style={{ display: "flex", alignItems: "center", gap: 10, margin: "2px 0 8px" }}>
      <div
        role="slider"
        tabIndex={0}
        aria-label={t("Позиция воспроизведения")}
        aria-valuemin={0}
        aria-valuemax={Math.round(duration)}
        aria-valuenow={Math.round(position)}
        aria-valuetext={formatPlayerTime(position)}
        onClick={(e) => {
          const rect = e.currentTarget.getBoundingClientRect();
          if (rect.width > 0) onSeek(((e.clientX - rect.left) / rect.width) * duration);
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
            e.preventDefault();
            onSeek(position + (e.key === "ArrowRight" ? 5 : -5));
          }
        }}
        style={{ position: "relative", flex: 1, height: 14, cursor: duration > 0 ? "pointer" : "default" }}
      >
        <div style={{ position: "absolute", left: 0, right: 0, top: 5, height: 4, borderRadius: 999, background: "var(--bg-4)", overflow: "hidden" }}>
          <div style={{ width: `${percent}%`, height: "100%", background: "var(--accent)", borderRadius: 999 }}/>
        </div>
      </div>
      <span style={{ font: "500 11px/1 var(--font-mono)", color: "var(--ink-mute)", whiteSpace: "nowrap" }}>
        {player.status === "loading" ? t("Загружаю…") : `${formatPlayerTime(position)} / ${formatPlayerTime(duration)}`}
      </span>
    </div>
  );
}

function ActionsMenu({ open, onToggle, actions }: {
  open: boolean;
  onToggle: () => void;
  actions: Array<{ label: string; icon: string; onClick: () => void; disabled?: boolean; danger?: boolean }>;
}) {
  return (
    <div data-menu-root style={{ position: "relative" }}>
      <button
        className="btn btn--ghost"
        onClick={onToggle}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("Действия")}
        style={{ height: 30, padding: "0 9px" }}
      >
        <Icon name="more" size={15}/>
      </button>
      {open && (
        <div
          role="menu"
          style={{
            position: "absolute",
            right: 0,
            top: "calc(100% + 4px)",
            minWidth: 100,
            padding: 4,
            background: "var(--bg-3)",
            border: "1px solid var(--line-strong)",
            borderRadius: "var(--radius-sm)",
            boxShadow: "var(--shadow-pop)",
            zIndex: 10,
            display: "grid",
            gap: 2,
          }}
        >
          {actions.map((action) => (
            <button
              key={action.label}
              role="menuitem"
              disabled={action.disabled}
              onClick={action.onClick}
              style={{
                appearance: "none",
                cursor: action.disabled ? "not-allowed" : "pointer",
                display: "flex",
                alignItems: "center",
                gap: 8,
                padding: "6px 8px",
                border: 0,
                borderRadius: "var(--radius-xs)",
                background: "transparent",
                color: action.danger ? "var(--err)" : "var(--ink)",
                font: "500 12px/1.1 var(--font-sans)",
                textAlign: "left",
                opacity: action.disabled ? 0.5 : 1,
              }}
              onMouseEnter={(ev) => { (ev.currentTarget as HTMLButtonElement).style.background = "var(--bg-4)"; }}
              onMouseLeave={(ev) => { (ev.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
            >
              <Icon name={action.icon} size={12}/>{action.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** Profiles to choose between: the name, and under it the model it actually
 *  calls — a profile name alone does not say where the text is going.
 *
 *  The empty id is not a profile but the route the flat fields describe, and it
 *  needs a row of its own all the same: it is what a config with no profiles
 *  runs on, and `CustomSelect` renders nothing at all when the value it is
 *  given matches no option. */
export function reprocessProfileOptions(aiConfig: AiConfig | null, value: string): Array<{ value: string; label: string; meta?: string }> {
  const profiles: AiProfile[] = aiConfig?.profiles ?? [];
  const options = profiles.map((profile) => ({
    value: profile.id,
    label: profile.name,
    meta: profile.model?.trim() || undefined,
  }));
  if (options.some((option) => option.value === value)) return options;
  return [{ value, label: aiTargetText(aiConfig) }, ...options];
}

/**
 * Manual LLM processing of one entry: pick a profile, run it, keep the result
 * or leave it.
 *
 * The run and the write are separate steps — «Прогнать» only asks the model,
 * and the history changes on «Заменить текст». The control this replaced
 * overwrote the row on the first click, with no way back and no way to see
 * what changed.
 */
function ReprocessPanel({
  entry, aiConfig, profileId, onProfileId, running, applying, preview, error, onRun, onApply,
}: {
  entry: HistoryEntry;
  aiConfig: AiConfig | null;
  profileId: string;
  onProfileId: (id: string) => void;
  running: boolean;
  applying: boolean;
  preview: HistoryAiPreview | null;
  error: string | null;
  onRun: () => void;
  onApply: () => void;
}) {
  const busy = running || applying;
  return (
    <div style={{ marginTop: 10, display: "grid", gap: 8 }}>
      <div className="flex-row" style={{ gap: 6, flexWrap: "wrap", alignItems: "center" }}>
        <div style={{ flex: "0 1 auto", minWidth: 180 }}>
          <CustomSelect
            value={profileId}
            options={reprocessProfileOptions(aiConfig, profileId)}
            onChange={onProfileId}
            disabled={busy}
            inlineMeta
            metaSeparator="dash"
          />
        </div>
        <button className="btn btn--primary" onClick={onRun} disabled={busy} aria-busy={running} style={{ height: "var(--control-h)" }}>
          {running && <span className="mini-spinner" aria-hidden="true"/>}
          {running ? t("Обрабатываю…") : t("Запустить")}
        </button>
      </div>

      {error && (
        <div role="alert" style={{ font: "500 11.5px/1.4 var(--font-sans)", color: "var(--err)" }}>{error}</div>
      )}

      {preview && (
        <div style={{ display: "grid", gap: 8 }}>
          {!preview.ok && (
            <div style={{ font: "400 11.5px/1.4 var(--font-sans)", color: "var(--ink-mute)" }}>{variantNote(preview.reason, false)}</div>
          )}
          <DiffBlock
            before={entry.text}
            after={preview.ok ? preview.text : preview.rejected_text ?? ""}
            title={preview.ok ? t("Diff: сейчас → новый вариант") : t("Diff: сейчас → вариант LLM")}
          />
          <div>
            <button className="btn btn--primary" onClick={onApply} disabled={busy} aria-busy={applying} style={{ height: 26 }}>
              {applying ? <span className="mini-spinner" aria-hidden="true"/> : <Icon name="check" size={11}/>}
              {applying ? t("Сохраняю") : t("Заменить текст")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function HistoryTextBlock({ title, text, copied = false, onCopy }: { title: string; text: string; copied?: boolean; onCopy?: () => void }) {
  return (
    <div style={{ marginTop: 10 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 6, marginBottom: 4 }}>
        <div style={{ flex: "0 1 auto", minWidth: 0, font: "600 10px/1 var(--font-mono)", color: "var(--ink-mute)", textTransform: "uppercase", letterSpacing: "0.04em" }}>{title}</div>
        <Hint text={t("Копировать: {p0}", { p0: title })}>
          <button
            className={copied ? "btn btn--primary" : "btn btn--ghost"}
            onClick={onCopy}
            aria-label={t("Копировать блок {p0}", { p0: title })}
            style={{ height: 22, padding: "0 6px" }}
          >
            <Icon name={copied ? "check" : "copy"} size={10}/>
          </button>
        </Hint>
      </div>
      <div style={{ font: "400 13px/1.5 var(--font-sans)", color: "var(--ink-dim)", whiteSpace: "pre-wrap", overflowWrap: "break-word" }}>
        {text}
      </div>
    </div>
  );
}

function EmptyState({ icon, title, hint }: { icon: string; title: string; hint: string }) {
  return (
    <div style={{ display: "grid", placeItems: "center", padding: "48px 24px", color: "var(--ink-mute)", textAlign: "center" }}>
      <div style={{ marginBottom: 12, opacity: 0.7 }}><Icon name={icon} size={32}/></div>
      <div style={{ font: "500 14px/1.3 var(--font-sans)", color: "var(--ink-dim)" }}>{title}</div>
      {hint && <div style={{ marginTop: 6, maxWidth: 380, font: "400 12px/1.5 var(--font-sans)" }}>{hint}</div>}
    </div>
  );
}
