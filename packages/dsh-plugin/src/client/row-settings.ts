/**
 * The folder picker switch, without React: on the plugin row's configuration page of DSH's
 * Plugins page and on the Remote Computer panel. Which slot key the row page registers under,
 * how the page reads the form DSH hands it and the panel reads the same form from DSH's
 * configForms service, what the switch writes and how it words the folder picker's state. DSH 0.2.2-rc.5 draws no form for a third-party row by itself: a row
 * gets a configure control only when an entry registered under its key
 * (dsh-client-ui-plugin-manager src/client/PluginManagerPage.tsx:1641-1644), and the settings
 * write only volatile fields (dsh-settings src/index.ts:383-390), so the page holds the one
 * volatile switch; the Hub address and the machine name stay in the profile's cordis.patch.yml.
 */
import { isFolderPickerState, type FolderPickerState } from '../shared/status'
import type { ConfigFormsService, ConfigPageForm, LiveConfigForm, SettingsPathOp } from './dsh-types'

/** `<package name>#<row id>` (config-ledger.ts:30-38): package.json name and the row id of cordis.patch.yml. */
export const ROW_CONFIG_KEY = '@dsh-remote-computer/plugin#dsh-remote-computer'

/** The row's id in cordis.patch.yml: the settings namespace DSH's forms and settings/mutate take. */
export const SETTINGS_NAMESPACE = 'dsh-remote-computer'

/** The volatile field the page edits (host/config.ts). */
export const FOLDER_PICKER_FIELD = 'browseDirectoryPicker'

/** The one-liner the Plugins page shows for the row when its package gives none. */
export const ROW_SUMMARY = 'Relays this DSH through your Hub; workspace folders can be picked in the page.'

/** The form DSH handed the entry, when it has the members the page uses; anything else reads as no form. */
export function readRowForm(value: unknown): ConfigPageForm | undefined {
  if (value === null || typeof value !== 'object') return undefined
  const form = value as Record<string, unknown>
  const state = form['state']
  if (typeof form['mutate'] !== 'function' || state === null || typeof state !== 'object') return undefined
  return value as ConfigPageForm
}

/**
 * The row's live form from DSH's configForms service (read with ctx.get, so the panel still shows
 * where the service is missing), when it has the members the panel uses.
 */
export function readLiveForm(service: unknown): LiveConfigForm | undefined {
  if (service === null || typeof service !== 'object' || typeof (service as ConfigFormsService).get !== 'function') return undefined
  let form: unknown
  try {
    form = (service as ConfigFormsService).get(SETTINGS_NAMESPACE)
  } catch {
    return undefined
  }
  if (form === null || typeof form !== 'object') return undefined
  const members = form as Record<string, unknown>
  return typeof members['getSnapshot'] === 'function' && typeof members['subscribe'] === 'function' && typeof members['mutate'] === 'function' ? (form as LiveConfigForm) : undefined
}

/** Why the switch cannot be changed right now, in plain words; undefined when it can (or a write runs). */
export function switchLockedWords(form: ConfigPageForm | undefined): string | undefined {
  if (form === undefined) return 'This DSH gives the page no settings form, so the switch cannot be changed here. Set browseDirectoryPicker in the plugin row of this profile\'s cordis.patch.yml instead.'
  if (form.state.status === 'loading') return 'Reading the setting from DSH...'
  if (form.state.status === 'unavailable') return 'DSH does not offer this setting to this page.'
  if (form.state.writable !== true) return 'DSH keeps this setting read only here.'
  return undefined
}

/** Whether the switch is on as DSH last accepted it: on unless the value says false (its default is on). */
export function folderPickerOn(form: ConfigPageForm | undefined): boolean {
  const value = form?.state.value
  return value === undefined || value === null || typeof value !== 'object' || value[FOLDER_PICKER_FIELD] !== false
}

/** Whether the page may write now: a form that DSH reports ready and writable, and no write under way. */
export function canWrite(form: ConfigPageForm | undefined, busy: boolean): boolean {
  return !busy && form !== undefined && form.state.status === 'ready' && form.state.writable === true
}

/** The write that turns the switch on or off. */
export function folderPickerOps(on: boolean): SettingsPathOp[] {
  return [{ op: 'set', path: [FOLDER_PICKER_FIELD], value: on }]
}

/** The status document's folder picker state, when it is one the page knows. */
export function folderPickerStateOf(doc: unknown): FolderPickerState | undefined {
  if (doc === null || typeof doc !== 'object') return undefined
  const value = (doc as Record<string, unknown>)['folderPicker']
  return isFolderPickerState(value) ? value : undefined
}

/** What serves a folder pick right now, in plain words. */
export function folderPickerWords(state: FolderPickerState): string {
  switch (state) {
    case 'in-page': return 'Now: the in-page folder browser.'
    case 'dsh': return 'Now: DSH\'s own picker. On this computer that is the system dialog, which opens on this screen.'
    case 'pending': return 'Waiting for DSH\'s picker to load...'
    case 'not-found': return 'This DSH has no picker the plugin can replace, so DSH keeps its own.'
    case 'failed': return 'The in-page browser could not be mounted; DSH\'s own picker is back. Turn the switch off and on to try again.'
  }
}
