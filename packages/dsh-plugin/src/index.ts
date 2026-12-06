/**
 * DSH Remote Computer plugin - Host half.
 *
 * The plugin joins this machine to the Hub with a one-time add-machine link and relays this
 * DSH's OWN official web page through the Hub (the gate library, @dsh-remote-computer/gate),
 * so other devices open it from the Hub's web page. Four resources, one ctx.effect each:
 * the gate's admission at the loopback listener, the four routes the page uses, the gate
 * itself, and the in-page workspace folder picker that replaces the system dialog while the row
 * says so (host/folder-picker.ts). A config change disposes them and re-applies the plugin,
 * except a change of the folder picker's switch alone: that field is volatile, so the plugin
 * follows it in place and the gate's tunnel stays up. It follows on 'app-boot/config-reload',
 * which DSH emits once a reconciliation settled and its activation check passed
 * (dsh-app-boot src/index.ts:416-427). Acting on the Loader's own 'loader/volatile-update'
 * instead swaps the picker entries during that check, which then finds a browse entry still
 * importing and rejects the whole settings write ("failed to import"; record of 2026-12-05).
 *
 * How the gate's loopback requests are admitted depends on the DSH at hand (host/
 * loopback-admission.ts): its authentication registry where there is one, else the official
 * cookie minted from the launch token the connection service hands out in process.
 */
import { homedir } from 'node:os'
import { join } from 'node:path'
import { Config, resolveConfig, type PluginConfig } from './host/config.js'
import type { DshContext, LoaderService, WebServerService } from './host/dsh-types.js'
import { autoPickerActive, FolderPickerSwitch } from './host/folder-picker.js'
import { GateService } from './host/gate-service.js'
import { loopbackAdmission } from './host/loopback-admission.js'
import { mountRoutes } from './host/routes.js'
import { PluginFiles } from './host/state-files.js'
import { GATE_HEADER } from './shared/status.js'

/** Must equal package.json name: the Loader row and the browser bundle id both use it. */
export const name = '@young1lin/dsh-remote-computer'

/** Required Host services; the Loader keeps the row waiting until `connection` exists. The web server is probed (Desktop has none). */
export const inject = ['connection']

export { Config }
export { loopbackAdmission }
export type { PluginConfig }

/** The plugin's own directory under the DSH home (`<DSH_HOME>/drc`): the device key, the Hub pin, the pending link, the name. */
export function drcDirOf(ctx: DshContext): string {
  const home = ctx.profileContext?.home ?? process.env['DSH_HOME'] ?? join(homedir(), '.dsh')
  return join(home, 'drc')
}

/** The web server, when this composition has one (dsh-host-webserver; the Desktop composition does not). */
export function pickWebServer(ctx: DshContext): WebServerService | undefined {
  const candidate = ctx.get('webServer', true)
  return candidate && typeof (candidate as WebServerService).register === 'function' && typeof (candidate as WebServerService).getOrigin === 'function' ? (candidate as WebServerService) : undefined
}

/** The Loader's root tree (cordis-plugin-loader), when this composition exposes one with the members the folder picker uses. */
export function pickLoader(ctx: DshContext): LoaderService | undefined {
  const candidate = ctx.get('loader', true) as Partial<LoaderService> | undefined
  return candidate && typeof candidate.create === 'function' && typeof candidate.remove === 'function' && typeof candidate.resolve === 'function' && typeof candidate.store === 'object' ? (candidate as LoaderService) : undefined
}

export async function apply(ctx: DshContext, config: unknown): Promise<void> {
  const cfg = resolveConfig(config)
  const log = ctx.logger('dsh-remote-computer')
  if (!cfg.enabled) {
    log.info('disabled by row config')
    return
  }
  const web = pickWebServer(ctx)
  if (!web || !ctx.connection) {
    // Nothing to relay (the Desktop composition has no web server), or no connection service to
    // be admitted by: stay idle, one line in the Host log.
    log.info(!web ? 'this DSH has no web server: the Remote Computer gate stays idle' : 'this DSH has no connection service: the Remote Computer gate stays idle')
    return
  }
  const files = new PluginFiles(drcDirOf(ctx))
  const admission = loopbackAdmission(ctx, web.getOrigin(), log)
  const gate = new GateService({ files, upstream: web.getOrigin(), loopback: admission.loopback, log })
  if (admission.secret !== undefined) gate.hide(admission.secret)

  ctx.effect(() => {
    const withdraw = admission.register()
    return () => withdraw()
  }, 'dsh-remote-computer: gate authentication')

  ctx.effect(() => mountRoutes({ web, status: gate.status, gate, files, config: { hubUrl: cfg.hubUrl, machineName: cfg.machineName }, log }), 'dsh-remote-computer: routes')

  ctx.effect(() => {
    log.info('loaded on profile ' + (ctx.profileContext?.name ?? '?') + ' (device directory ' + files.dir + ', upstream ' + web.getOrigin() + ', hub ' + (cfg.hubUrl || 'from the link') + ')')
    void gate.configure({ hubUrl: cfg.hubUrl, machineName: cfg.machineName })
    return () => gate.stop('stopped')
  }, 'dsh-remote-computer: gate')

  const loader = pickLoader(ctx)
  if (!loader) {
    gate.status.set({ folderPicker: cfg.browseDirectoryPicker.get() ? 'not-found' : 'dsh' })
    return
  }
  const picker = new FolderPickerSwitch(loader, log, state => gate.status.set({ folderPicker: state }))
  const follow = (): void => void picker.set(cfg.browseDirectoryPicker.get())
  ctx.effect(() => {
    const unlisten = ctx.on('app-boot/config-reload', follow)
    return async () => {
      unlisten()
      await picker.dispose()
    }
  }, 'dsh-remote-computer: folder picker')
  // In a running DSH (this plugin added, enabled or reconfigured on the Plugins page), DSH judges
  // every entry once this plugin's activation settled (dsh-app-boot src/index.ts:410-426): the
  // first swap belongs to the activation, so the judgment never meets a picker entry still
  // importing. At boot DSH's picker is still loading; the swap then waits for it in the background.
  const running = autoPickerActive(loader)
  follow()
  if (running) await picker.settled()
}
