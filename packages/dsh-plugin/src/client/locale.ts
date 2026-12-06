/**
 * The words of the page in DSH's languages. DSH's locale service (@deepseek-ai/dsh-client-locale)
 * keeps the language the person chose in DSH's settings and resolves every key through that
 * language's fallback chain, English last; the plugin registers its own dictionaries there under
 * one namespace, so the page speaks the language DSH is in and changes with it.
 *
 * The service is read when the page needs it, not when the plugin starts: like the row's form
 * (main.tsx), it need not be there yet while DSH is still bringing up its own plugins. Until it
 * can be read, and in a DSH without it, the page speaks English from its own table.
 */
import type { ClientContext, LocaleRuntime, LocaleSnapshot } from './dsh-types'
import { en, type Key } from './locales/en'
import { zh } from './locales/zh'

/** The namespace of the plugin's dictionaries: its texts have one owner. */
export const NAMESPACE = 'dsh-remote-computer'

/** One text of the page in the reader's language: a key with its `{name}` placeholders filled from params. */
export type Translate = (key: Key, params?: Record<string, string | number>) => string

/** What a mounted page renders with: the translator and the snapshot it renders again on. */
export interface Words {
  t: Translate
  /** The BCP 47 tag of the language in effect, for the Intl classes. */
  language: () => string
  subscribe: (listener: () => void) => () => void
  getSnapshot: () => LocaleSnapshot
}

/** A template with its `{name}` placeholders filled; one without a param stays as written (DSH's own rule). */
export function format(template: string, params?: Record<string, string | number>): string {
  if (params === undefined) return template
  return template.replace(/\{(\w+)\}/g, (whole, name: string) => (name in params ? String(params[name]) : whole))
}

/** The tag the Intl classes take for one of DSH's language ids. */
export function intlTag(language: string): string {
  const lower = language.toLowerCase()
  return lower === 'zh' || lower.startsWith('zh-') ? 'zh-CN' : 'en'
}

const ENGLISH: LocaleSnapshot = { active: 'en', revision: 0 }

/** The English table alone: the words of a page that has no translator. */
export const englishWords: Words = {
  t: (key, params) => format(en[key], params),
  language: () => 'en',
  subscribe: () => () => {},
  getSnapshot: () => ENGLISH,
}

/** A key every registration settles first: what tells whether DSH's translator knows the page's words. */
const PROBE: Key = 'common.cancel'
const LABEL = 'dsh-remote-computer: the words of its page'

/**
 * The words of the plugin's pages, over DSH's locale service once it can be read. The
 * dictionaries are registered there the first time a page asks (and go with the plugin), and the
 * page renders again whenever DSH's language changes or the service appears.
 */
export function installWords(ctx: ClientContext): Words {
  const listeners = new Set<() => void>()
  let translate: Translate | undefined
  let language: () => string = () => 'en'
  let snapshot: () => LocaleSnapshot = () => ENGLISH
  /** Set when DSH refused the registration or the plugin is going away: no further attempts, one line in the log. */
  let refused = false

  /** Forgets the service that was attached: the next text attaches again, to the service there is then. */
  const forget = (): void => {
    translate = undefined
    language = () => 'en'
    snapshot = () => ENGLISH
  }

  const attach = (): Translate | undefined => {
    const runtime = ctx.get('locale', true) as LocaleRuntime | undefined
    // A service that was replaced takes its tables with it, and the translator it handed out then answers
    // the key itself. That is seen on the next text, before a page can show it. DSH's `bind` gives one
    // translator per namespace for as long as the service is the same, so a translator the service no
    // longer gives belongs to a service that is gone.
    if (translate !== undefined && (runtime === undefined || runtime.bind(NAMESPACE) !== translate || translate(PROBE) === PROBE)) forget()
    if (translate !== undefined) return translate
    if (refused) return undefined
    try {
      if (runtime === undefined || typeof runtime.bind !== 'function') return undefined
      const bound: Translate = runtime.bind(NAMESPACE)
      // DSH's translator answers a key it does not know with the key itself.
      if (bound(PROBE) === PROBE) {
        ctx.effect(() => runtime.register(NAMESPACE, { en, zh }), LABEL)
        if (bound(PROBE) === PROBE) throw new Error('DSH did not take the dictionaries of ' + NAMESPACE)
      }
      const stop = runtime.subscribe(() => {
        for (const listener of [...listeners]) listener()
      })
      ctx.effect(() => stop, LABEL)
      translate = bound
      language = () => intlTag(runtime.getSnapshot().active)
      snapshot = () => runtime.getSnapshot()
      // A page mounted while the service was not there yet reads English until it is told.
      for (const listener of [...listeners]) listener()
      return translate
    } catch (error) {
      // A DSH that refuses the registration, or a plugin that is going away: the page stays readable in English.
      refused = true
      // The context of a plugin that is going away takes no effect (cordis's INACTIVE_EFFECT): expected, not logged.
      if ((error as { code?: unknown } | null)?.code !== 'INACTIVE_EFFECT') {
        ctx.logger?.error('[dsh-remote-computer] ' + String((error as Error)?.message ?? error))
      }
      return undefined
    }
  }

  return {
    t: (key, params) => {
      const bound = attach()
      return bound === undefined ? format(en[key], params) : bound(key, params)
    },
    language: () => {
      attach()
      return language()
    },
    subscribe: (listener) => {
      listeners.add(listener)
      attach()
      return () => {
        listeners.delete(listener)
      }
    },
    getSnapshot: () => snapshot(),
  }
}
