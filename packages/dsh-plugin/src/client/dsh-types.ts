/**
 * Hand-written typing of the browser-side DSH surface this plugin touches. The slot packages
 * exist only as module-table keys inside the shell bundle, so the contract is summarized here
 * from the packages that declare it: dsh-client-ui-slots (inject/register) and
 * dsh-client-ui-layout / ui-sidebar (the `main` panel and the `sidebar.panellist` row).
 */
import type { ReactNode } from 'react'

export type SlotComponent = (props: Record<string, unknown>) => ReactNode

export interface SlotRegistration {
  /** Target slot key. */
  name: string
  /** Keyed dispatch key (`main` panels). */
  key?: string
  /** List entry id; for sidebar.panellist it must equal the main panel key. */
  id?: string
  order?: number
  label?: string | (() => string)
  locale?: string
  inject?: () => Record<string, unknown>
}

export interface SlotsService {
  /** Register into a slot once it is declared; the entries go with the plugin. */
  inject(name: string, factory: () => unknown): unknown
  register(options: SlotRegistration, component: SlotComponent): unknown
}

export interface ClientLogger {
  info(...args: unknown[]): void
  warn(...args: unknown[]): void
  error(...args: unknown[]): void
}

/**
 * DSH's locale service (dsh-client-locale 0.2.2-rc.5, lib/client/index.d.ts: LocaleRuntime): the
 * dictionaries of every namespace by language, the language in effect and the chain each key is
 * resolved through (English last). `bind` hands a translator of stable identity, `subscribe` and
 * `getSnapshot` render a page again on a change of language, `register` adds the dictionaries of a
 * namespace (its baseline languages are `en` and `zh`) and returns their disposer.
 */
export interface LocaleSnapshot {
  /** The language id in effect (`en`, `zh`, ...). */
  active: string
  revision: number
}

export interface LocaleRuntime {
  register(namespace: string, dictionaries: Record<string, Record<string, string>>): () => void
  bind(namespace: string): (key: string, params?: Record<string, unknown>) => string
  subscribe(listener: () => void): () => void
  getSnapshot(): LocaleSnapshot
}

export interface ClientContext {
  effect(execute: () => () => void, label?: string): unknown
  get(name: string, optional?: true): unknown
  slots: SlotsService
  logger?: ClientLogger
}

/**
 * What the Plugins page hands a `plugins.row.config` entry (dsh-client-ui-plugin-manager
 * src/client/slot-contract.ts:25-31 and 189-195): the view it asks for and, for `page`, the
 * form over the row's settings namespace, which DSH builds from the row's volatile fields
 * (PluginManagerPage.tsx:1565-1569; the snapshot: dsh-client-ui-settings
 * src/client/config-form-types.ts:8-31; the operations: dsh-settings src/index.ts:81-83).
 */
export interface ConfigFormSnapshot {
  status: 'loading' | 'ready' | 'unavailable'
  value: Record<string, unknown> | undefined
  revision: number | undefined
  writable: boolean
}

export type SettingsPathOp = { op: 'set'; path: readonly string[]; value: unknown } | { op: 'unset'; path: readonly string[] }

export interface ConfigPageForm {
  readonly state: ConfigFormSnapshot
  /** Resolves true when the Host accepted the write, false when it refused; a transport failure rejects. */
  readonly mutate: (ops: readonly SettingsPathOp[], expectedRevision?: number) => Promise<boolean>
}

/**
 * One settings namespace's shared form from DSH's `configForms` service
 * (dsh-client-ui-settings src/client/config-form-types.ts, `ConfigForm`): the snapshot keeps its
 * reference until the next change, and writes are queued in order.
 */
export interface LiveConfigForm {
  getSnapshot(): ConfigFormSnapshot
  subscribe(listener: () => void): () => void
  mutate(ops: readonly SettingsPathOp[], expectedRevision?: number): Promise<boolean>
}

/**
 * DSH's `configForms` service (dsh-client-ui-settings src/client/config-form.ts:284-293): `get`
 * hands the shared, cached form of one Host plugin entry, by the entry's row id. The Plugins page
 * builds its row forms from the same service (dsh-client-ui-plugin-manager
 * src/client/manager-store.ts:763, PluginManagerPage.tsx:1801).
 */
export interface ConfigFormsService {
  get(entryId: string): LiveConfigForm
}
