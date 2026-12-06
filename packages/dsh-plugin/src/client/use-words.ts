import { useSyncExternalStore } from 'react'
import type { Translate, Words } from './locale'

/** The translator in the language DSH is in; the page renders again when that language changes. */
export function useWords(words: Words): Translate {
  useSyncExternalStore(words.subscribe, words.getSnapshot, words.getSnapshot)
  return words.t
}
