import Schema from '@deepseek-ai/schemastery'
import { MACHINE_NAME_MAX, normalizeMachineName, plainTextHub, tunnelOf } from '../shared/status.js'

/**
 * Loader-row configuration: the row's `config` in the profile's cordis.patch.yml. Defaults
 * live here only; cordis.patch.yml is an injection layer above them.
 *
 * The Hub address (optional: the add-machine link pasted on the page names its Hub too), the
 * name shown in the Hub (optional: the page's own name field is the default), and whether a
 * workspace folder is picked in the page rather than in the system dialog (on by default: the
 * system dialog opens on this computer's screen, out of sight of a remote browser;
 * host/folder-picker.ts).
 *
 * `browseDirectoryPicker` is volatile (schemastery `.volatile()`): DSH's settings expose and
 * write a plugin's volatile fields only (dsh-settings src/index.ts:302-309 and 383-390,
 * src/schema.ts:37-47), which the row's Configure page on the Plugins page edits
 * (client/row-settings.ts), and the Loader commits a volatile-only change into the running
 * plugin's reference instead of restarting it (cordis-plugin-loader src/config/entry.ts:144-199).
 * So the switch takes effect without a restart and the gate's tunnel stays up. `hubUrl` and
 * `machineName` are not volatile: DSH 0.2.2-rc.5 has no form for them, they are edited in the
 * profile's cordis.patch.yml.
 * The Hub has no Rooms since 2026-12-05: a join link binds the machine to the account that
 * issued it, and nothing here names a Room.
 */
export const Config = Schema.object({
  enabled: Schema.boolean().default(true).description('Load the plugin on this Host'),
  hubUrl: Schema.string().default('').description('Hub address (wss://hub.example/tunnel or https://hub.example; ws:// or http:// only for a Hub on this machine); leave empty when the add-machine link names the Hub'),
  machineName: Schema.string().default('').description('Name shown in the Hub (empty = the name saved on the Remote Computer page, else this computer\'s host name)'),
  browseDirectoryPicker: Schema.boolean().default(true).description('Pick workspace folders in the page instead of the system dialog, which opens on the screen of this computer, out of sight of a remote browser').volatile(),
})

/** A value the Loader may change while the plugin runs (cosmokit's Volatile: get() answers the current one). */
export interface LiveValue<T> {
  get(): T
}

function isLive(value: unknown): value is LiveValue<unknown> {
  return value !== null && typeof value === 'object' && typeof (value as { get?: unknown }).get === 'function'
}

export interface PluginConfig {
  enabled: boolean
  /** Trimmed; '' when the row leaves the Hub to the pasted link or to the join this machine already did. */
  hubUrl: string
  /** Trimmed; '' when the row leaves the name to the page. */
  machineName: string
  /** Replace DSH's system folder dialog with its in-page folder browser (host/folder-picker.ts); read it again on `loader/volatile-update`. */
  browseDirectoryPicker: LiveValue<boolean>
}

/**
 * Validate the row config and fill defaults. An address that names no Hub or a name the
 * page would not accept throws (the fiber fails loud); an empty
 * field is the default and never throws. The Host passes the config it parsed with Config;
 * its `browseDirectoryPicker` reference is the one the Loader updates, so it is kept as it
 * is rather than parsed into a new one.
 */
export function resolveConfig(input: unknown): PluginConfig {
  const record: Record<string, unknown> = input === null || typeof input !== 'object' ? {} : { ...(input as Record<string, unknown>) }
  // Config refuses a reference where it parses a boolean, so the live one is taken out first.
  const given = record['browseDirectoryPicker']
  if (isLive(given)) delete record['browseDirectoryPicker']
  const value = Config(record)
  const hubUrl = typeof value.hubUrl === 'string' ? value.hubUrl.trim() : ''
  if (hubUrl && tunnelOf(hubUrl) === undefined) throw new Error('dsh-remote-computer: hubUrl must be a ws://, wss://, http:// or https:// Hub address')
  const plain = hubUrl ? plainTextHub(hubUrl) : undefined
  if (plain !== undefined) throw new Error('dsh-remote-computer: hubUrl: ' + plain)
  const machineName = typeof value.machineName === 'string' ? value.machineName.trim() : ''
  if (machineName && normalizeMachineName(machineName) === undefined) throw new Error('dsh-remote-computer: machineName must be 1-' + MACHINE_NAME_MAX + ' characters without control characters')
  const parsed: unknown = value.browseDirectoryPicker
  const source = isLive(given) ? given : isLive(parsed) ? parsed : undefined
  const fixed = given !== false && parsed !== false
  const browseDirectoryPicker: LiveValue<boolean> = source ? { get: () => source.get() !== false } : { get: () => fixed }
  return { enabled: value.enabled !== false, hubUrl, machineName, browseDirectoryPicker }
}
