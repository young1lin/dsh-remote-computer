/**
 * DSH Remote Computer plugin - browser half.
 *
 * Registers ONE keyed `main` panel (PANEL_ID) and ONE `sidebar.panellist` row with the
 * same id; the sidebar owns the button and opens the panel. The page polls the Host half's
 * status document and drives its four routes. The row's Configure page on DSH's Plugins page
 * is the keyed `plugins.row.config` entry (row-settings.ts). The folder picker switch shows in
 * both: the panel reads the row's form from DSH's configForms service, looked up with ctx.get
 * rather than injected, so a composition without it still shows the panel (without the switch).
 * While the browser half is loaded its stylesheet stays in the document and the status read at
 * load waits for the panel's first opening (status-cache.ts), so the panel's first frame is
 * styled and shows the machine's state. Every word of the page is the language DSH is in: the
 * plugin registers its English and Chinese tables with DSH's locale service (locale.ts), looked up
 * with ctx.get the same way, and follows the language chosen in DSH's settings.
 */
import type { ClientContext, SlotComponent } from './dsh-types'
import { PANEL_ID, GatePage } from './gate-page'
import { PanelIcon } from './panel-icon'
import { installWords } from './locale'
import { readLiveForm, ROW_CONFIG_KEY } from './row-settings'
import { RowSettings } from './row-settings-page'
import { seedStatus } from './status-cache'
import { acquireStyle } from './styles'

/** Must equal package.json name: the module system looks the row up by Loader entry name. */
export const name = '@young1lin/dsh-remote-computer'

/** slots is a hard dependency (the Inject object form); the page needs nothing else from the shell (configForms and locale are looked up). */
export const inject = { slots: true }

export function apply(ctx: ClientContext): void {
  const report = (error: unknown): void => {
    const message = '[dsh-remote-computer] ' + String((error as Error)?.stack ?? error)
    console.error(message)
    ctx.logger?.error(message)
  }
  ctx.effect(() => {
    const releaseStyle = acquireStyle()
    const forgetStatus = seedStatus()
    return () => {
      forgetStatus()
      releaseStyle()
    }
  }, 'dsh-remote-computer: stylesheet and first status')
  const words = installWords(ctx)
  const settingsForm = () => readLiveForm(ctx.get('configForms', true))
  const Panel: SlotComponent = () => <GatePage settingsForm={settingsForm} words={words} />
  /** The row's Configure page: DSH's Plugins page calls it with its own props; the words are added here. */
  const Configure: SlotComponent = (props) => <RowSettings {...props} words={words} />
  try {
    ctx.slots.inject('main', function* () {
      yield ctx.slots.register({ name: 'main', key: PANEL_ID }, Panel)
    })
  } catch (error) {
    report(error)
  }
  try {
    ctx.slots.inject('sidebar.panellist', () => ctx.slots.register({ name: 'sidebar.panellist', id: PANEL_ID, order: 10, label: () => 'Remote Computer' }, PanelIcon))
  } catch (error) {
    report(error)
  }
  try {
    ctx.slots.inject('plugins.row.config', () => ctx.slots.register({ name: 'plugins.row.config', key: ROW_CONFIG_KEY }, Configure))
  } catch (error) {
    report(error)
  }
}
