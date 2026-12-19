//! UI localization.
//!
//! The key is the Russian text itself, as in gettext. There are deliberately
//! no separate identifiers: a key registry has to be maintained in parallel
//! with the code, it drifts apart, and `t("settings.autoPaste.hint")` cannot be
//! proof-read by eye. Here a missing translation falls back to the key, that is
//! to the Russian original — the worst case is mixed language, not a blank
//! button.
//!
//! The price: editing the Russian copy breaks the link to the translation.
//! That is caught by `check-i18n.mjs`, which reconciles the keys in the code
//! with the keys in the dictionary.
//!
//! LLM prompts and saved user content belong to the language of speech and
//! must not switch with the UI. Untouched preview samples and rule suggestions
//! are localized teaching examples; saved rules and edited drafts stay verbatim.

import { useSyncExternalStore } from "react";

export const LOCALE_LABELS = {
  ru: "Русский", en: "English", de: "Deutsch", fr: "Français", es: "Español",
  it: "Italiano", "pt-BR": "Português (Brasil)", "pt-PT": "Português (Portugal)",
  uk: "Українська", pl: "Polski", nl: "Nederlands", tr: "Türkçe", cs: "Čeština",
  ro: "Română", "zh-Hans": "简体中文", "zh-Hant": "繁體中文", ja: "日本語", ko: "한국어",
} as const;
export type Locale = keyof typeof LOCALE_LABELS;
export const LOCALES = Object.keys(LOCALE_LABELS) as Locale[];
export type Dictionary = Record<string, string | string[]>;

let dictionary: Dictionary | undefined;
const loaded = new Map<Locale, Promise<Dictionary>>();

let current: Locale = "ru";
let requested: Locale = "ru";
const listeners = new Set<() => void>();

export function getLocale(): Locale {
  return current;
}

// Keep the previous interface until the requested dictionary is ready.
// An older import must never undo a more recent selection.
export async function setLocale(locale: Locale): Promise<void> {
  requested = locale;
  if (current === locale) return;
  let next: Dictionary | undefined;
  if (locale !== "ru") {
    const pending = loaded.get(locale) ?? (locale === "en"
      ? import("./en").then(module => module.en)
      : import(`./locales/${locale}.json`).then(module => module.default as Dictionary));
    loaded.set(locale, pending);
    try {
      next = await pending;
    } catch (error) {
      loaded.delete(locale);
      console.warn("Could not load interface language", locale, error);
      if (requested === locale && locale !== "en") await setLocale("en");
      return;
    }
  }
  if (requested !== locale || current === locale) return;
  dictionary = next;
  current = locale;
  document.documentElement.lang = locale;
  for (const listener of listeners) listener();
}

export function subscribeLocale(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/**
 * Subscription to a language change. Calling it once at the root is enough:
 * `t()` reads module state, so re-rendering the root is sufficient for the whole
 * tree to update. A separate hook in every component would only multiply
 * subscriptions to no benefit.
 */
export function useLocale(): Locale {
  return useSyncExternalStore(subscribeLocale, getLocale, getLocale);
}

export function detectLocale(): Locale {
  const tags = typeof navigator === "undefined" ? [] : navigator.languages?.length ? navigator.languages : [navigator.language];
  for (const tag of tags) {
    const [base, region] = tag.toLowerCase().split(/[.@]/)[0].split(/[-_]/);
    if (base === "pt") return region === "pt" ? "pt-PT" : "pt-BR";
    if (base === "zh") return ["hant", "hk", "tw", "mo"].includes(region) ? "zh-Hant" : "zh-Hans";
    if (isLocale(base)) return base;
  }
  return "en";
}

// STT models expect base language codes even for regional interface variants.
export function speechLanguage(locale: Locale): string {
  return locale.split("-")[0];
}

export function isLocale(value: unknown): value is Locale {
  return typeof value === "string" && (LOCALES as readonly string[]).includes(value);
}

/**
 * Apply the language from config. An empty value means "follow the system":
 * old configs have no such field at all, and forcing Russian on them merely
 * because the app was written in Russian would be wrong.
 */
export function applyLocaleFromConfig(value: unknown): Promise<void> {
  return setLocale(isLocale(value) ? value : detectLocale());
}

/**
 * Tag for `toLocaleDateString`. Dates and numbers must follow the UI language,
 * otherwise you get "Aug 15" in the Russian build.
 */
export function localeTag(): string {
  return current === "ru" ? "ru-RU" : current === "en" ? "en-US" : current;
}

const decimals = new Map<string, Intl.NumberFormat>();
export function formatDecimal(value: number, digits: number): string {
  const key = `${current}:${digits}`;
  let format = decimals.get(key);
  if (!format) {
    format = new Intl.NumberFormat(localeTag(), {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
      useGrouping: false,
    });
    decimals.set(key, format);
  }
  return format.format(value);
}

/**
 * Substitutes `{name}` from `params`. A placeholder with no value is left as
 * is: a visible `{count}` in the UI is a bug that should be noticed, while a
 * silent blank is a bug that will not be.
 */
function interpolate(template: string, params?: Record<string, string | number>): string {
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (whole, name: string) =>
    name in params ? String(params[name]) : whole,
  );
}

function lookup(key: string): string | string[] | undefined {
  return dictionary?.[key];
}

/** Translate a string. The key is the Russian original. */
export function t(key: string, params?: Record<string, string | number>): string {
  const found = lookup(key);
  const template = typeof found === "string" ? found : key;
  return interpolate(template, params);
}

/**
 * Plural forms.
 *
 * Russian needs three forms, English two, and picking them requires knowing the
 * language — which is why this is a separate function rather than `t()` with a
 * parameter. `forms` holds the Russian forms (one / two / five); a translation
 * keeps its own in an array of whatever length its language needs.
 */
export function tPlural(count: number, forms: [string, string, string], params?: Record<string, string | number>): string {
  const found = lookup(forms.join("|"));
  const localized = Array.isArray(found) ? found : forms;
  const index = pluralIndex(count, Array.isArray(found) ? current : "ru", localized.length);
  return interpolate(localized[index] ?? localized[localized.length - 1], { count, ...params });
}

const plurals = new Map<Locale, Intl.PluralRules>();
function pluralIndex(count: number, locale: Locale, formCount: number): number {
  let rules = plurals.get(locale);
  if (!rules) {
    rules = new Intl.PluralRules(locale);
    plurals.set(locale, rules);
  }
  const category = rules.select(count);
  if (category === "one") return 0;
  if (category === "few" && formCount === 3) return 1;
  return formCount - 1;
}
