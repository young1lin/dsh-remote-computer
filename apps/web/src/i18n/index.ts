// The web app's languages: Simplified Chinese and English. Every text of the app is in the dictionaries under
// src/locales (one file per area and language); a page calls the translator with a key and never holds a
// sentence. Without a stored choice the app speaks Chinese: Chinese is the project's primary language and
// English its secondary one (the owner's decision of 2026-12-06). The reader's choice is kept in the browser's
// storage, applies at once in every open tab and is written to the document's language. A text the Chinese
// dictionary lacks falls back to the English one (the types already refuse a missing text). A template's
// `{name}` placeholders are filled from the call's params.
import { useCallback, useSyncExternalStore } from 'react';
import { en, type MessageKey } from '../locales/en/index.ts';
import { zh } from '../locales/zh/index.ts';

export type { MessageKey } from '../locales/en/index.ts';

export type Locale = 'en' | 'zh';

/** The locales in the order the language control shows them: the primary language first. */
export const LOCALES: readonly Locale[] = ['zh', 'en'];

/** The locale of a browser that has not chosen one. */
export const DEFAULT_LOCALE: Locale = 'zh';

export type Params = Record<string, string | number>;

/** One text of the app in the reader's language. */
export type Translate = (key: MessageKey, params?: Params) => string;

const DICTIONARIES: Record<Locale, Readonly<Record<string, string>>> = { en, zh };
const STORAGE_KEY = 'drc.locale';

/** The BCP 47 tag the Intl classes and the document's language take for a locale. */
export function intlTag(locale: Locale): string {
  return locale === 'zh' ? 'zh-CN' : 'en';
}

/** A template with its `{name}` placeholders filled; a placeholder without a param stays as written. */
export function format(template: string, params?: Params): string {
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (whole, name: string) => (Object.hasOwn(params, name) ? String(params[name]) : whole));
}

/** The locale for what the storage holds: a stored choice, else the default. */
export function localeFor(stored: string | null): Locale {
  return stored === 'en' || stored === 'zh' ? stored : DEFAULT_LOCALE;
}

/** Whether the app has a text under a key. */
export function hasText(key: string): key is MessageKey {
  return Object.hasOwn(en, key);
}

/** The text of a key: the locale's own, else the English one, else the key itself. */
export function translate(locale: Locale, key: MessageKey, params?: Params): string {
  const text = DICTIONARIES[locale][key] ?? en[key];
  return text === undefined ? key : format(text, params);
}

let current: Locale | null = null;
const listeners = new Set<() => void>();

function readStored(): string | null {
  try {
    return window.localStorage.getItem(STORAGE_KEY);
  } catch {
    // Storage refused: the default language.
    return null;
  }
}

/** The current locale: the reader's choice, else the default. The same value until it changes. */
export function getLocale(): Locale {
  if (current === null) current = localeFor(readStored());
  return current;
}

/** Chooses the locale: kept in the storage, written to the document and applied in every mounted page. */
export function setLocale(locale: Locale): void {
  current = locale;
  try {
    window.localStorage.setItem(STORAGE_KEY, locale);
  } catch {
    // Storage refused: the choice lasts for this page.
  }
  document.documentElement.lang = intlTag(locale);
  for (const listener of listeners) listener();
}

export function subscribeLocale(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Writes the document's language and follows the choice made in another tab. Called once at start. */
export function initI18n(): void {
  document.documentElement.lang = intlTag(getLocale());
  window.addEventListener('storage', (event) => {
    if (event.key !== null && event.key !== STORAGE_KEY) return;
    // A cleared key is the default language again, as a cleared theme is the system's.
    const next = localeFor(readStored());
    if (next !== current) setLocale(next);
  });
}

/** The current locale, re-rendering the caller when it changes. */
export function useLocale(): Locale {
  return useSyncExternalStore(subscribeLocale, getLocale, () => DEFAULT_LOCALE);
}

/** The translator in the current locale; its identity changes only when the locale does. */
export function useT(): Translate {
  const locale = useLocale();
  return useCallback((key: MessageKey, params?: Params) => translate(locale, key, params), [locale]);
}
