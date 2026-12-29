import { useEffect, useState } from "react";
import { CustomSelect, type SelectOption } from "../../components/CustomSelect";
import { applyLocaleFromConfig, getLocale, isLocale, LOCALE_LABELS, LOCALES, speechLanguage, t, useLocale, type Locale } from "../../i18n";
import type { ModelInfo } from "../../bridge/types";
import { catalogLanguage, fallbackLanguage, modelLanguages, speechLanguages } from "../modelCatalog";
import type { ConfigChanged } from "./controls";

// The UI language. Deliberately separate from LanguagePicker: that one is about
// the speech language, and confusing the two is expensive — picking «English» in
// the hope of switching the interface breaks Russian dictation.
export function UiLanguagePicker({ value, onConfigChanged }: { value?: Locale; onConfigChanged: ConfigChanged }) {
  const current = isLocale(value) ? value : getLocale();
  const [saving, setSaving] = useState(false);
  return (
    <div className="lang-row__ui-language">
      <CustomSelect
        ariaLabel={t("Язык интерфейса")}
        searchable
        value={current}
        disabled={saving}
        options={LOCALES.map((locale) => ({ value: locale, label: LOCALE_LABELS[locale] }))}
        onChange={(next) => {
          if (!isLocale(next) || saving || next === current) return;
          // The saved config updates every window's locale. A failed write
          // must leave this window in the same language as the others.
          setSaving(true);
          void onConfigChanged({ ui_language: next }).then((saved) => {
            if (saved) applyLocaleFromConfig(saved.ui_language);
          }).finally(() => setSaving(false));
        }}
      />
    </div>
  );
}

export function LanguagePicker({ language, model, models, onConfigChanged }: { language?: string; model?: ModelInfo; models: ModelInfo[]; onConfigChanged: ConfigChanged }) {
  // A model with a closed language list decides for that list itself: both
  // English-only Whisper builds and GigaAM produce garbage rather than an error
  // on a foreign language.
  const correction = fallbackLanguage(model, language);
  useEffect(() => {
    if (correction) void onConfigChanged({ language: correction });
  }, [correction, onConfigChanged]);
  // The same list as in the catalog: it would be odd to be able to download a
  // German model yet unable to say you are dictating in German. There are
  // deliberately no flags — a language is not a country, and English and Arabic
  // have a dozen each.
  // «Авто» and the language names are built at render time for the current
  // locale, which loads after the first render and changes with the interface.
  const locale = speechLanguage(useLocale());
  const options: Array<SelectOption<string>> = [
    { value: "auto", label: t("Авто"), icon: "globe" },
    ...speechLanguages(model, models).map((item) => ({
      value: item.code,
      label: item.name,
      meta: item.code.toUpperCase(),
    })),
  ];
  const fallback = fallbackLanguage(model, locale) ?? locale;
  const value = correction ?? (language?.trim() || fallback);
  const selected = modelLanguages(model) ? value : catalogLanguage(value);
  return <CustomSelect className="custom-select--language" value={selected} options={options} searchable inlineMeta onChange={(next) => void onConfigChanged({ language: next })}/>;
}
