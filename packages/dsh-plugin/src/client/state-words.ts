import { formatMatchCode, originOf, waitingForConfirmation, type PluginState, type StatusDocument } from '../shared/status'
import { englishWords, type Translate } from './locale'

/** The tone of a state as the shell's StateDot and Tag read it. */
export type StateTone = 'idle' | 'ongoing' | 'done' | 'error' | 'warning'

/** What the status section says: the state in plain words, its word for the title's tag, the lines under it, and the Hub's machines page when it has one. */
export interface StateView {
  title: string
  /** One or two words for the tag beside the page title. */
  badge: string
  tone: StateTone
  lines: string[]
  /** The https origin of the Hub + /machines, when the address names a Hub. */
  hubPage?: string
}

/** The Hub's machines page of a status document, when its address names a Hub. */
export function hubPageOf(hubUrl: string): string | undefined {
  const origin = originOf(hubUrl)
  return origin === undefined ? undefined : origin + '/machines'
}

/** The dot's tone from a state alone: no fact a status carries changes it but a waiting confirmation, which only the joined state has. */
const TONE_OF: Record<PluginState, StateTone> = { 'no-web-server': 'idle', idle: 'idle', connecting: 'ongoing', joined: 'done', 'bad-ticket': 'error', 'hub-changed': 'error', revoked: 'error', offline: 'warning', stopped: 'idle' }

/** The dot's tone for the header, from a state alone (the facts a status carries are not needed). */
export function toneOf(state: PluginState | undefined): StateTone {
  return state === undefined ? 'idle' : TONE_OF[state]
}

/** "123456" as the page prints it big: "123 456"; anything else as it is. */
export function matchCodeText(code: string): string {
  return formatMatchCode(code)
}

/**
 * The state as a person reads it, in the words of the translator (English when a caller gives none).
 * 'idle' means two things: no Hub address at all (the row config is empty and nothing was ever
 * joined) is Not configured; an address without a join is Not joined. The gate's own detail line
 * is shown by the page as it is.
 */
export function stateView(status: StatusDocument, t: Translate = englishWords.t): StateView {
  const hubPage = hubPageOf(status.hubUrl)
  switch (status.state) {
    case 'no-web-server':
      return { title: t('state.no_web_server.title'), badge: t('state.no_web_server.badge'), tone: 'idle', lines: [t('state.no_web_server.line')] }
    case 'idle':
      return status.hubUrl
        ? { title: t('state.not_joined.title'), badge: t('state.not_joined.badge'), tone: 'idle', lines: [t('state.not_joined.line')] }
        : { title: t('state.not_configured.title'), badge: t('state.not_configured.badge'), tone: 'idle', lines: [t('state.not_configured.line')] }
    case 'connecting':
      return { title: t('state.connecting.title'), badge: t('state.connecting.badge'), tone: 'ongoing', lines: [t('state.connecting.line', { url: status.hubUrl })] }
    case 'joined': {
      const open = hubPage ? t('state.open_from_hub', { url: hubPage }) : ''
      if (waitingForConfirmation(status)) {
        // Right after a join on a link: the Hub lists this machine and grants nothing until the code is confirmed there.
        return {
          title: t('state.waiting.title', { code: formatMatchCode(status.matchCode ?? '') }),
          badge: t('state.waiting.badge'),
          tone: 'ongoing',
          lines: [status.name ? t('state.waiting.joined_as', { name: status.name }) : '', t('state.waiting.compare')],
          hubPage,
        }
      }
      if (status.grantExpiresAtMs !== undefined) {
        const grant = status.grantExpiresAtMs === null ? t('state.grant.never') : t('state.grant.expires', { date: new Date(status.grantExpiresAtMs).toISOString().slice(0, 10) })
        return {
          title: status.name ? t('state.paired.title', { name: status.name }) : t('state.paired.title_bare'),
          badge: t('state.paired.badge'),
          tone: 'done',
          lines: [t('state.paired.line', { grant }), open],
          hubPage,
        }
      }
      return {
        title: status.name ? t('state.joined.title', { name: status.name }) : t('state.joined.title_bare'),
        badge: t('state.joined.badge'),
        tone: 'done',
        lines: [open],
        hubPage,
      }
    }
    case 'bad-ticket':
      return { title: t('state.bad_link.title'), badge: t('state.bad_link.badge'), tone: 'error', lines: [t('state.bad_link.line')] }
    case 'hub-changed':
      return { title: t('state.hub_changed.title'), badge: t('state.hub_changed.badge'), tone: 'error', lines: [t('state.hub_changed.line')] }
    case 'revoked':
      return { title: t('state.revoked.title'), badge: t('state.revoked.badge'), tone: 'error', lines: [t('state.revoked.line')] }
    case 'offline':
      return { title: t('state.offline.title'), badge: t('state.offline.badge'), tone: 'warning', lines: [t('state.offline.line')] }
    case 'stopped':
      return { title: t('state.stopped.title'), badge: t('state.stopped.badge'), tone: 'idle', lines: [t('state.stopped.line')] }
  }
}
