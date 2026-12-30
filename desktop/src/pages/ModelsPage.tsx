import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { PageHeader } from "../components/Shell";
import { Icon } from "../components/Icon";
import { Hint } from "../components/Hint";
import { CustomSelect, useOutsideClose, type SelectOption } from "../components/CustomSelect";
import { useAnchoredMenu } from "../components/anchoredMenu";
import type { ConfigResult, ModelInfo } from "../bridge/types";
import { t } from "../i18n";
import { ModelActionOverlays, useModelActions } from "./modelActions";
import { formatFileSize } from "./fileSize";
import { downloadSpaceText } from "./modelAssessment";
import { ModelMeters } from "./ModelMeters";
import { useModelAssessments } from "./useModelAssessments";
import type { ModelAssessment } from "../bridge/modelAssessments";
import {
  catalogLanguages,
  EMPTY_FILTERS,
  familySections,
  fallbackModels,
  filterModels,
  languageList,
  languageSummary,
  modelMetadata,
  packLanguages,
  type CatalogFilters,
} from "./modelCatalog";

type Props = {
  models: ModelInfo[];
  config: ConfigResult | null;
  onConfigChanged: (partial: Partial<ConfigResult>) => Promise<ConfigResult | null>;
  onRefreshModels: (finishedPreparation?: string) => Promise<void>;
};

export function ModelsPage({ models, config, onConfigChanged, onRefreshModels }: Props) {
  const assessmentContext = useMemo(() => ({ models, config }), [models, config]);
  const assessments = useModelAssessments(assessmentContext);
  const [filters, setFilters] = useState<CatalogFilters>(EMPTY_FILTERS);
  const [packId, setPackId] = useState<string>();
  // Collapsed families. What is stored is the collapsed ones, not the expanded
  // ones: the catalog opens fully, and a newly appearing family must not hide
  // just because nobody has expanded it.
  const [collapsed, setCollapsed] = useState<string[]>([]);
  const visible = models.length ? models : fallbackModels();
  const selectedId = config?.model ?? visible.find((model) => model.selected)?.id ?? visible[0]?.id ?? "";
  const actions = useModelActions({
    models: visible,
    value: selectedId,
    language: config?.language,
    onConfigChanged,
    onRefreshModels,
  });

  // The catalog includes files found in the models folder: they may have
  // appeared or disappeared while the app sat on another tab.
  useEffect(() => {
    void onRefreshModels();
  }, [onRefreshModels]);

  // The language list is built from the catalog itself: the filter must cover
  // what the models cover, not what somebody once typed in by hand. The filter
  // asks "will it transcribe my language", so a model passes when the language
  // is in its list.
  // Built at render time: the labels follow the current interface language.
  const languageOptions: Array<SelectOption<string>> = [
    { value: "all", label: t("Все языки"), icon: "globe" },
    ...catalogLanguages(visible).map((language) => ({
      value: language.code,
      label: language.name,
      meta: language.code.toUpperCase(),
    })),
  ];

  const sections = useMemo(
    () => familySections(filterModels(visible, filters)),
    [visible, filters],
  );
  const nothingFound = sections.length === 0;

  return (
    <div className="page">
      <PageHeader title={t("Модели распознавания")}/>

      <div className="model-catalog__toolbar">
        <div className="model-catalog__search">
          <Icon name="search" size={13}/>
          <input
            className="field"
            type="search"
            value={filters.query}
            placeholder={t("Поиск по названию")}
            aria-label={t("Поиск по названию")}
            onChange={(event) => setFilters((current) => ({ ...current, query: event.target.value }))}
          />
        </div>
        <CustomSelect
          value={filters.language}
          options={languageOptions}
          searchable
          inlineMeta
          onChange={(next) => setFilters((current) => ({ ...current, language: next }))}
        />
        <label className="checkbox-row">
          <input
            className="checkbox"
            type="checkbox"
            checked={filters.onlyDownloaded}
            onChange={(event) => setFilters((current) => ({ ...current, onlyDownloaded: event.target.checked }))}
          />
          {t("Только скачанные")}
        </label>
      </div>

      {nothingFound && (
        <section className="card model-catalog__empty">
          <p>{t("Ничего не нашлось. Попробуйте другое название или снимите фильтры.")}</p>
        </section>
      )}

      {sections.map((section) => {
        const isCollapsed = collapsed.includes(section.family);
        const packs = section.models[0]?.engine === "tinyasr" ? section.models : null;
        const preferred = packs?.find(m => m.id === packId)
          ?? packs?.find(m => m.id === selectedId)
          ?? packs?.find(m => m.languages?.includes(config?.language ?? ""))
          ?? packs?.[0];
        return (
          <section key={section.family} className="model-catalog__section">
            <button
              className="model-catalog__section-title"
              type="button"
              aria-expanded={!isCollapsed}
              onClick={() => setCollapsed((current) => (
                current.includes(section.family)
                  ? current.filter((family) => family !== section.family)
                  : [...current, section.family]
              ))}
            >
              <Icon name="chev-down" size={13} className={isCollapsed ? "model-catalog__chev model-catalog__chev--closed" : "model-catalog__chev"}/>
              {section.family}
              {packs && <span className="model-packs__count">{packs.length}</span>}
            </button>
            {!isCollapsed && (
              <div className="model-grid">
                {packs && preferred ? (
                  <PackCard
                    packs={packs}
                    model={preferred}
                    onChange={setPackId}
                    active={preferred.id === selectedId}
                    busy={actions.isBusy(preferred.id)}
                    assessment={assessments.values[preferred.id]}
                    onUse={() => actions.requestSelect(preferred)}
                    onDownload={() => void actions.startDownload(preferred)}
                    onDelete={() => actions.requestDelete(preferred)}
                  />
                ) : section.models.map((model) => (
                  <ModelCard
                    key={model.id}
                    model={model}
                    assessment={assessments.values[model.id]}
                    active={model.id === selectedId}
                    busy={actions.isBusy(model.id)}
                    onSelect={() => actions.requestSelect(model)}
                    onDownload={() => void actions.startDownload(model)}
                    onDelete={() => actions.requestDelete(model)}
                    onCache={() => actions.requestCache(model)}
                  />
                ))}
              </div>
            )}
          </section>
        );
      })}

      <ModelActionOverlays actions={actions}/>
    </div>
  );
}

function DownloadSpaceWarning({ assessment }: { assessment: ModelAssessment }) {
  return (
    <Hint asChild text={downloadSpaceText(assessment)}>
      <button type="button" className="model-meter" data-warning="true" aria-label={t("Не хватает места")} onClick={(event) => event.stopPropagation()}>
        {t("Не хватает места")}<Icon name="info" size={11}/>
      </button>
    </Hint>
  );
}

function StreamingBadge() {
  return (
    <Hint asChild text={t("Показывает текст по ходу диктовки, не дожидаясь конца записи.")}><span className="model-card2__param">
      <Icon name="spark" size={11}/>
      {t("Потоковая")}
    </span></Hint>
  );
}

function PackCard({ packs, model, onChange, active, busy, assessment, onUse, onDownload, onDelete }: {
  packs: ModelInfo[];
  model: ModelInfo;
  onChange: (id: string) => void;
  active: boolean;
  busy: boolean;
  assessment?: ModelAssessment;
  onUse: () => void;
  onDownload: () => void;
  onDelete: () => void;
}) {
  const options = packs.map(pack => ({
    value: pack.id,
    label: packLanguages(pack),
    searchTerms: [...(pack.languages ?? []), languageList(pack), pack.label],
    icon: pack.downloaded ? "folder" : "globe",
    meta: [pack.label.replace(/^TinyASR /, ""), pack.downloaded ? t("Скачан") : pack.size].join(" · "),
  }));
  const installed = model.downloaded;
  const insufficient = !installed && !busy && assessment?.download?.insufficient;
  const state = installed ? (active ? "model-card2--active" : "model-card2--installed") : "";
  return (
    <article data-testid="tinyasr-packs" className={`model-card2 model-packs ${state}`}>
      <div className="model-packs__head">
        <span className="model-card2__name">{t("Языковой пакет")}</span>
        {model.streaming && <StreamingBadge/>}
        <ModelMeters value={assessment}/>
      </div>
      <div className="model-packs__row">
        <CustomSelect
          ariaLabel={t("Языковой пакет")}
          className="custom-select--grow"
          value={model.id}
          options={options}
          onChange={onChange}
          searchable
          wrapLabels
        />
        {installed && active ? (
          <span className="model-packs__active"><Icon name="check" size={14}/>{model.loaded ? t("В памяти") : t("Выбран")}</span>
        ) : insufficient ? (
          <DownloadSpaceWarning assessment={assessment}/>
        ) : (
          <button type="button" className="btn btn--primary" disabled={busy} onClick={installed ? onUse : onDownload}>
            {busy ? <span className="mini-spinner"/> : <Icon name={installed ? "check" : "download"} size={14}/>}
            {installed ? t("Выбрать") : t("Скачать")}
          </button>
        )}
        {installed && <CardMenu busy={busy} onDelete={onDelete}/>}
      </div>
      <span className="model-card2__meta">{modelMetadata(model)}</span>
    </article>
  );
}

/**
 * The card's menu.
 *
 * Deletion lives under the three dots rather than as a button in the row: the
 * whole card became the selection button, and a second action beside it must be
 * noticeably quieter than the first — otherwise "delete" ends up one stray click
 * away from "select".
 */
function CardMenu({ busy, onDelete, cache, onCache }: {
  busy: boolean;
  onDelete: () => void;
  cache?: ModelInfo["load_cache"];
  onCache?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const { menuRef, style, placed } = useAnchoredMenu(open, anchorRef, 160, "end");
  useEffect(() => {
    if (open && placed) menuRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
  }, [menuRef, open, placed]);
  useOutsideClose(open, anchorRef, () => setOpen(false), menuRef);
  return (
    // A click on the menu must not reach the card: the card is all one
    // selection button.
    <div ref={anchorRef} className="model-card2__menu" onClick={(event) => event.stopPropagation()}>
      <button
        className="model-card2__more"
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("Действия с моделью")}
        disabled={busy}
        onClick={() => setOpen((current) => !current)}
      >
        {busy ? <span className="mini-spinner"/> : <Icon name="more" size={15}/>}
      </button>
      {open && createPortal((
        <div className={`custom-select__menu ${cache ? "row-menu__list" : "card-menu"}`} role="menu" ref={menuRef} style={style}>
          {cache && onCache && (
            <button type="button" className="custom-select__option" role="menuitem"
              onClick={() => { setOpen(false); onCache(); }}>
              <Icon name="spark" size={13}/>
              <span className="custom-select__text"><span className="custom-select__label">
                {cache.state === "absent" ? t("Подготовить кэш") :
                  cache.state === "preparing" ? t("Отменить подготовку") : t("Удалить кэш")}
              </span></span>
            </button>
          )}
          <button
            className="custom-select__option card-menu__item--danger"
            disabled={cache?.state === "preparing"}
            type="button"
            role="menuitem"
            onClick={() => { setOpen(false); onDelete(); }}
          >
            <Icon name="trash" size={13}/>
            <span className="custom-select__text"><span className="custom-select__label">{t("Удалить")}</span></span>
          </button>
        </div>
      ), document.body)}
    </div>
  );
}

function ModelCard({ model, assessment, active, busy, onSelect, onDownload, onDelete, onCache }: {
  model: ModelInfo;
  assessment?: ModelAssessment;
  active: boolean;
  busy: boolean;
  onSelect: () => void;
  onDownload: () => void;
  onDelete: () => void;
  onCache: () => void;
}) {
  const installed = model.downloaded || model.local;
  const insufficient = !installed && !busy && assessment?.download?.insufficient;
  // The summary lists the languages itself when there are few of them, and a
  // bubble repeating that list adds nothing; it is worth reading only when
  // the summary is a count.
  const summary = languageSummary(model);
  const languages = languageList(model);
  const metadata = modelMetadata(model);
  // The outline answers one question — "which of them is working right now":
  // green for the selected one, orange for one downloaded in reserve, plain for
  // one still to download. Green used to mark the model in memory while the
  // selection was not marked at all, and the selected model was
  // indistinguishable from a merely downloaded one — memory is reported
  // separately by the «В памяти» label.
  //
  // Green requires the file as well as the selection. `selectedId` is whatever
  // the config names, downloaded or not, and on a fresh install that is
  // `large-v3` with nothing on disk: without this condition the very first
  // screen marked a model as working right next to the app's own "nothing to
  // transcribe with" pill.
  const state = [
    "model-card2",
    active && installed ? "model-card2--active" : installed ? "model-card2--installed" : "",
  ].filter(Boolean).join(" ");
  return (
    // The whole card is the selection button: a separate «Выбрать» repeated
    // what the user was already aiming at with the mouse and cost a row.
    <article
      data-testid={`model-${model.id}`}
      className={state}
      role="button"
      tabIndex={0}
      aria-pressed={active}
      onClick={() => { if (!insufficient) onSelect(); }}
      onKeyDown={(event) => {
        if (event.target !== event.currentTarget || (event.key !== "Enter" && event.key !== " ")) return;
        event.preventDefault();
        if (!insufficient) onSelect();
      }}
    >
      <div className="model-card2__head">
        <span className="model-card2__name">{model.label}</span>
        {/* Memory by label, disk and selection by outline: in Russian
            «скачана» and «загружена» are too alike for two adjacent labels to
            separate a file on disk from a model in RAM. */}
        {model.loaded && (
          <Hint asChild text={t("Модель загружена в память и готова к распознаванию.")}><span className="model-card2__state model-card2__state--memory">
            {t("В памяти")}
          </span></Hint>
        )}
        {model.local && <span className="model-card2__state model-card2__state--own">{t("Свой файл")}</span>}
        {/* A user's own file is deleted from here too. What differs is not the
            presence of a button but that the app cannot download it again —
            which is what the confirmation says. */}
        {installed && <CardMenu busy={busy} onDelete={onDelete} cache={model.load_cache} onCache={onCache}/>}
      </div>

      {/* The model's properties on one line and in one form: language and
          streaming answer the same question, "what can it do". A non-streaming
          model says nothing about it: "no" here is the absence of a line, not a
          line with the word "no". */}
      <div className="model-card2__params">
        <div className="model-card2__capabilities">
        <Hint asChild ifClipped={languages === summary} text={languages || undefined}><span className="model-card2__param model-card2__param--wide">
          <Icon name="globe" size={11}/>
          {summary}
        </span></Hint>
        {model.streaming && <StreamingBadge/>}
        </div>
        <ModelMeters value={assessment}/>
      </div>

      <div className="model-card2__foot">
        {/* The line is the bubble's own text, so the bubble is only the way
            to read it when the card is too narrow to show it whole. */}
        <Hint asChild ifClipped text={metadata}><span className="model-card2__meta">
          {metadata}
        </span></Hint>
        {installed && model.load_cache && model.load_cache.state !== "absent" && (
          <Hint asChild text={formatFileSize(model.load_cache.bytes)}>
            <span className="model-card2__state model-card2__state--own">
              {model.load_cache.state === "ready" ? t("Кэш") :
                model.load_cache.state === "invalid" ? t("Кэш устарел") : t("Подготовка…")}
            </span>
          </Hint>
        )}
        {/* Downloading is the only button on the card: everything else is done
            by clicking the card itself. One icon instead of a word: labelling
            the single action means spending a row on the obvious. */}
        {!installed && (
          <span className="model-card2__actions">
            {insufficient ? <DownloadSpaceWarning assessment={assessment}/> : <Hint text={t("Скачать модель")}>
              <button
                className="btn btn--primary btn--icon btn--sm"
                type="button"
                aria-label={t("Скачать модель")}
                disabled={busy}
                onClick={(event) => { event.stopPropagation(); onDownload(); }}
              >
                {busy ? <span className="mini-spinner"/> : <Icon name="download" size={14}/>}
              </button>
            </Hint>}
          </span>
        )}
      </div>
    </article>
  );
}
