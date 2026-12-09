// Where an Open lands the machine page (owner decision of 2026-12-09): this tab, as the line always
// did, or a new tab. The choice is a browser-stored preference, asked once at the first Open (with a
// "remember my choice" box) and editable afterwards in the Settings dialog; without a stored choice the
// first Open asks, and the effective default stays this tab. The pattern follows src/theme.ts: a storage
// that refuses answers null, and a choice made in another tab arrives through the storage event.
import { useSyncExternalStore } from 'react';

export type OpenMode = 'same-tab' | 'new-tab';

/** The storage entry of the reader's choice. */
export const OPEN_MODE_STORAGE_KEY = 'drc.openMode';

/** The stored choice, or null when nothing usable is stored (a storage that refuses answers the same). */
export function storedOpenMode(storage: Pick<Storage, 'getItem'> | null): OpenMode | null {
  try {
    const value = storage?.getItem(OPEN_MODE_STORAGE_KEY);
    return value === 'same-tab' || value === 'new-tab' ? value : null;
  } catch {
    return null;
  }
}

/** The mode in effect: the reader's choice, else this tab (the status quo). */
export function effectiveOpenMode(stored: OpenMode | null): OpenMode {
  return stored ?? 'same-tab';
}

/** What a first-time choice does: the mode for this open, and what to keep when it is remembered. */
export function choiceOutcome(chosen: OpenMode, remember: boolean): { mode: OpenMode; persist: OpenMode | null } {
  return { mode: chosen, persist: remember ? chosen : null };
}

/** The browser's storage, or null when the browser refuses it. */
function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

const listeners = new Set<() => void>();

function publish(): void {
  for (const listener of listeners) listener();
}

/** The stored choice, read fresh so a write in this tab or another is seen at once. */
export function getOpenModeChoice(): OpenMode | null {
  return storedOpenMode(storage());
}

/** Keeps the choice (or clears it with null); a refused storage leaves the choice for this page only. */
export function setOpenMode(mode: OpenMode | null): void {
  try {
    if (mode === null) storage()?.removeItem(OPEN_MODE_STORAGE_KEY);
    else storage()?.setItem(OPEN_MODE_STORAGE_KEY, mode);
  } catch {
    // Storage refused: the choice lasts for this page.
  }
  publish();
}

export function subscribeOpenMode(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Follows the choice made in another tab. Called once. */
export function initOpenMode(): void {
  window.addEventListener('storage', (event) => {
    if (event.key === null || event.key === OPEN_MODE_STORAGE_KEY) publish();
  });
}

/** The stored choice, re-rendering the caller when it changes; null while nothing is chosen. */
export function useOpenModeChoice(): OpenMode | null {
  return useSyncExternalStore(subscribeOpenMode, getOpenModeChoice, () => null);
}
