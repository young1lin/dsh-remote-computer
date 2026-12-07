// The light and dark theme of the web app. The colours are DSH's design tokens (src/dsh-tokens.css): the light
// set on body, the dark set under body[data-ds-dark-theme], the attribute DSH's own ThemePresenter sets. The
// reader's choice is kept in the browser's storage, applied before the first paint by
// public/assets/theme-init.js (the same rule written twice for a plain blocking script: theme.test.ts holds the
// two together) and at once in every open tab; without a choice the system preference decides and is followed.
import { useSyncExternalStore } from 'react';

export type Theme = 'light' | 'dark';
export type ThemeChoice = Theme | 'system';

/** The storage entry of the reader's choice. */
export const THEME_STORAGE_KEY = 'drc.theme';

/** The attribute DSH's dark palette hangs on. */
export const DARK_ATTRIBUTE = 'data-ds-dark-theme';

export function isDark(theme: Theme): boolean {
  return theme === 'dark';
}

/** The stored choice, or null when nothing usable is stored (a storage that refuses answers the same). */
export function storedTheme(storage: Pick<Storage, 'getItem'> | null): Theme | null {
  try {
    const value = storage?.getItem(THEME_STORAGE_KEY);
    return value === 'light' || value === 'dark' ? value : null;
  } catch {
    return null;
  }
}

/** The theme the system asks for. */
export function systemTheme(systemDark: boolean): Theme {
  return systemDark ? 'dark' : 'light';
}

/** The theme in effect: the reader's choice, else the system's. */
export function themeOf(stored: Theme | null, systemDark: boolean): Theme {
  return stored ?? systemTheme(systemDark);
}

/** Sets the attribute the dark palette hangs on, or removes it for the light one. */
export function applyTheme(theme: Theme, body: Element = document.body): void {
  body.toggleAttribute(DARK_ATTRIBUTE, isDark(theme));
}

let current: Theme | null = null;
let choice: ThemeChoice | null = null;
const listeners = new Set<() => void>();

const systemDark = () => window.matchMedia('(prefers-color-scheme: dark)').matches;

/** The browser's storage, or null when the browser refuses it. */
function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

function getThemeChoice(): ThemeChoice {
  return choice ??= storedTheme(storage()) ?? 'system';
}

function readTheme(): Theme {
  const selected = getThemeChoice();
  return selected === 'system' ? systemTheme(systemDark()) : selected;
}

/** The current theme. The same value until it changes. */
export function getTheme(): Theme {
  if (current === null) current = readTheme();
  return current;
}

function publish(theme: Theme): void {
  current = theme;
  applyTheme(theme);
  for (const listener of listeners) listener();
}

/** Chooses the theme: kept in the storage and applied at once. */
export function setTheme(theme: ThemeChoice): void {
  choice = theme;
  try {
    if (theme === 'system') storage()?.removeItem(THEME_STORAGE_KEY);
    else storage()?.setItem(THEME_STORAGE_KEY, theme);
  } catch {
    // Storage refused: the choice lasts for this page.
  }
  publish(readTheme());
}

export function subscribeTheme(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Applies the theme at start, then follows the system preference while nothing is chosen and the choice made
 * in another tab. Called once. */
export function initTheme(): void {
  const follow = () => {
    const next = readTheme();
    if (next !== current) publish(next);
  };
  current = readTheme();
  applyTheme(current);
  window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', follow);
  window.addEventListener('storage', (event) => {
    if (event.key === null || event.key === THEME_STORAGE_KEY) {
      choice = null;
      publish(readTheme());
    }
  });
}

/** The current theme, re-rendering the caller when it changes. */
export function useTheme(): Theme {
  return useSyncExternalStore(subscribeTheme, getTheme, () => 'light');
}

export function useThemeChoice(): ThemeChoice {
  return useSyncExternalStore(subscribeTheme, getThemeChoice, () => 'system');
}
