/**
 * The workspace folder picker a remote browser can use (owner decision of 2026-12-05,
 * docs/implement/plugin-folder-picker-2026-12-05.md).
 *
 * DSH's web composition picks its directory picker once at boot (dsh-host-directory-picker-auto,
 * src/resolve.ts:55-61): on Windows and macOS, with a loopback bind, no trusted remote authority
 * and no SSH launch, it mounts the native chooser, which opens on this computer's screen. Through
 * the Hub the browser is elsewhere, yet every one of those facts still holds (the gate reaches
 * DSH on loopback), so a remote "Add workspace" opens a dialog nobody in front of the browser sees.
 *
 * While the row's `browseDirectoryPicker` is on (the default), this swaps the two entries the auto
 * picker mounted (the native backend and its browser surface) for the browse pair, DSH's in-page
 * folder browser that lists this computer's folders. Only those in-memory entries are touched:
 * they live in the Loader's root tree, whose commits are no-ops (cordis-plugin-loader
 * src/index.ts:179-181), while the auto entry itself sits in the profile's Include, which writes
 * every change back to cordis.patch.yml (cordis-plugin-include src/index.ts:202-240). So nothing of
 * the profile changes, and a DSH that starts without this plugin has its own picker again.
 * Undoing it removes the browse pair and restarts the auto entry's fiber, which mounts what it
 * resolves again (its unmount skips the entries already gone: src/index.ts:84-94).
 * FolderPickerSwitch follows the switch while the plugin runs: the field is volatile, so turning
 * it off or on in DSH's settings does not restart the plugin (host/config.ts); the plugin applies
 * the switch after DSH's reconciliation settled (index.ts), never during it.
 */
import type { FolderPickerState } from '../shared/status.js'
import type { DshLogger, LoaderEntry, LoaderService } from './dsh-types.js'

export type { FolderPickerState }

/** The adaptive picker the web composition mounts (dsh-web-app cordis.patch.yml, id `directory-picker`). */
export const AUTO_PICKER = '@deepseek-ai/dsh-host-directory-picker-auto'
/** Backend, then browser surface: the order the auto picker mounts them in (src/index.ts:45-60, 96-103). */
export const NATIVE_PICKER = ['@deepseek-ai/dsh-host-directory-picker-native', '@deepseek-ai/dsh-client-ui-directory-picker-native'] as const
export const BROWSE_PICKER = ['@deepseek-ai/dsh-host-directory-picker-browse', '@deepseek-ai/dsh-client-ui-directory-picker-browse'] as const

/** cordis lib/types/fiber.d.ts:67-73: FiberState.ACTIVE (a const enum, so its value is spelled here). */
const FIBER_ACTIVE = 2

export interface FolderPickerOptions {
  /** How many times to look for the auto picker's entries before giving up (boot can be slow). */
  attempts?: number
  intervalMs?: number
  sleep?: (ms: number) => Promise<void>
}

/** Depth-first search of the Loader's trees, nested Includes included, for an entry of a package. */
export function findEntry(store: Record<string, LoaderEntry>, name: string): LoaderEntry | undefined {
  for (const entry of Object.values(store)) {
    if (entry.options.name === name) return entry
    const nested = entry.subtree ? findEntry(entry.subtree.store, name) : undefined
    if (nested) return nested
  }
  return undefined
}

/** Whether DSH's auto picker runs: then it has mounted its pair (its apply awaits both fibers: src/index.ts:96-103). */
export function autoPickerActive(loader: LoaderService): boolean {
  return findEntry(loader.store, AUTO_PICKER)?.fiber?.state === FIBER_ACTIVE
}

/** The root tree's own entries of the given packages, in the order of `names`. */
function rootEntries(loader: LoaderService, names: readonly string[]): LoaderEntry[] {
  const found = Object.values(loader.store).filter(entry => names.includes(entry.options.name))
  return found.sort((a, b) => names.indexOf(a.options.name) - names.indexOf(b.options.name))
}

/** Stop and remove one root entry the way the auto picker unmounts its own (dispose, remove, await). */
async function unmount(loader: LoaderService, id: string): Promise<void> {
  const entry = loader.store[id]
  if (entry === undefined) return
  const disposal = entry.fiber?.dispose()
  loader.remove(id)
  await disposal
}

/** Undoes a swap when called; `settled` resolves once the swap itself ended (done, given up or rolled back). */
export type PinnedPicker = (() => Promise<void>) & { readonly settled: Promise<void> }

/**
 * Start the swap; the returned disposer undoes it (the plugin's effect runs it when the row is
 * reconfigured or unloaded). `report` receives every state change.
 */
export function pinBrowsePicker(loader: LoaderService, log: DshLogger, report: (state: FolderPickerState) => void, options: FolderPickerOptions = {}): PinnedPicker {
  const attempts = options.attempts ?? 240
  const intervalMs = options.intervalMs ?? 250
  const sleep = options.sleep ?? ((ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms)))
  let stopped = false
  /** True once the native pair was removed: from then on, undoing restarts the auto entry. */
  let swapped = false
  const mounted: string[] = []

  const restore = async (): Promise<void> => {
    for (const id of mounted.splice(0).reverse()) await unmount(loader, id)
    if (!swapped) return
    swapped = false
    const auto = findEntry(loader.store, AUTO_PICKER)
    if (auto?.fiber && auto.fiber.state === FIBER_ACTIVE) await auto.fiber.restart()
  }

  const swap = async (): Promise<void> => {
    report('pending')
    for (let attempt = 0; attempt < attempts && !stopped; attempt++) {
      if (attempt > 0) await sleep(intervalMs)
      if (stopped) return
      if (!autoPickerActive(loader)) continue
      if (rootEntries(loader, BROWSE_PICKER).length > 0) {
        report('in-page')
        log.info('folder picker: DSH already serves the in-page browser')
        return
      }
      const native = rootEntries(loader, NATIVE_PICKER)
      // A running auto entry has mounted its pair, so neither pair in the root tree means another
      // picker serves (a newer DSH, another composition): it is left alone.
      if (native.length === 0) break
      // Surface first, then backend: the reverse of the mount order, as the auto picker unmounts.
      swapped = true
      for (const entry of native.reverse()) await unmount(loader, entry.options.id)
      for (const name of BROWSE_PICKER) {
        const id = await loader.create({ name })
        mounted.push(id)
        const entry = loader.resolve(id)
        if (entry.fiber === undefined) throw new Error('failed to load ' + name)
        await entry.fiber.await()
        // A fiber can settle without running (failed, or waiting for a service): DSH's own
        // activation check would report it, so it counts as a failed swap and is undone.
        if (entry.fiber.state !== FIBER_ACTIVE) throw new Error(name + ' did not start (fiber state ' + String(entry.fiber.state) + ')')
      }
      if (stopped) return
      report('in-page')
      log.info('folder picker: the in-page browser replaces the system dialog (Configure on this plugin row of the Plugins page turns this off)')
      return
    }
    if (!stopped) {
      report('not-found')
      log.info('folder picker: no picker of ' + AUTO_PICKER + ' found; DSH keeps its own')
    }
  }

  const task = swap().catch(async (error: unknown) => {
    log.warn('folder picker: the swap failed, DSH\'s own picker is put back: ' + String((error as Error)?.message ?? error))
    report('failed')
    await restore().catch((cause: unknown) => log.warn('folder picker: putting DSH\'s picker back failed: ' + String((cause as Error)?.message ?? cause)))
  })

  const undo = async (): Promise<void> => {
    stopped = true
    await task
    await restore().catch((error: unknown) => log.warn('folder picker: putting DSH\'s picker back failed: ' + String((error as Error)?.message ?? error)))
  }
  return Object.assign(undo, { settled: task })
}

/**
 * Follows the row's live switch: on starts the swap (pinBrowsePicker), off undoes it and leaves
 * the picker to DSH. Changes run one at a time in the order they came; dispose() undoes the swap
 * for good (the plugin's effect runs it when the plugin stops).
 */
export class FolderPickerSwitch {
  private undo: PinnedPicker | undefined
  private queue: Promise<void> = Promise.resolve()
  private disposed = false

  constructor(
    private readonly loader: LoaderService,
    private readonly log: DshLogger,
    private readonly report: (state: FolderPickerState) => void,
    private readonly options: FolderPickerOptions = {},
  ) {}

  /** Turn the in-page picker on or off; resolves once this change and every earlier one are done. */
  set(on: boolean): Promise<void> {
    if (this.disposed) return this.queue
    return this.enqueue(async () => {
      if (this.disposed) return
      if (on) {
        this.undo ??= pinBrowsePicker(this.loader, this.log, this.report, this.options)
        return
      }
      await this.release()
      this.report('dsh')
    })
  }

  /**
   * Resolves once the changes asked so far are applied, the swap an `on` started included. That
   * swap may wait for DSH's picker to load: only await this when autoPickerActive() said it runs.
   */
  async settled(): Promise<void> {
    await this.queue
    await this.undo?.settled
  }

  dispose(): Promise<void> {
    this.disposed = true
    return this.enqueue(() => this.release())
  }

  private async release(): Promise<void> {
    const undo = this.undo
    this.undo = undefined
    if (undo) await undo()
  }

  private enqueue(step: () => Promise<void>): Promise<void> {
    this.queue = this.queue.then(step).catch((error: unknown) => this.log.warn('folder picker: ' + String((error as Error)?.message ?? error)))
    return this.queue
  }
}
