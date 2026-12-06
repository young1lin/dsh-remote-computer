import { formatMatchCode, originOf, waitingForConfirmation, type PluginState, type StatusDocument } from '../shared/status'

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

/**
 * The state as a person reads it. 'idle' means two things: no Hub address at all (the row
 * config is empty and nothing was ever joined) is Not configured; an address without a join
 * is Not joined. The gate's own detail line is shown by the page as it is.
 */
export function stateView(status: StatusDocument): StateView {
  const hubPage = hubPageOf(status.hubUrl)
  switch (status.state) {
    case 'no-web-server':
      return { title: 'This DSH has no web server', badge: 'No web server', tone: 'idle', lines: ['The Remote Computer gate relays the DSH web page through the Hub, and the Desktop app has no web server to relay.'] }
    case 'idle':
      return status.hubUrl
        ? { title: 'Not joined to a Hub', badge: 'Not joined', tone: 'idle', lines: ['This machine is not joined to a Hub. Paste its add-machine link below.'] }
        : { title: 'Not configured', badge: 'Not configured', tone: 'idle', lines: ['Paste the add-machine link from your Hub below.'] }
    case 'connecting':
      return { title: 'Connecting', badge: 'Connecting', tone: 'ongoing', lines: ['Reaching the Hub at ' + status.hubUrl + '...'] }
    case 'joined': {
      const open = hubPage ? 'Open it from your Hub: ' + hubPage : ''
      if (waitingForConfirmation(status)) {
        // Right after a join on a link: the Hub lists this machine and grants nothing until the code is confirmed there.
        return {
          title: 'Paired, waiting for the Hub to confirm the code ' + formatMatchCode(status.matchCode ?? ''),
          badge: 'Waiting for the Hub',
          tone: 'ongoing',
          lines: [status.name ? 'Joined as ' + status.name + '.' : '', 'Compare it with the Hub page and confirm there.'],
          hubPage,
        }
      }
      if (status.grantExpiresAtMs !== undefined) {
        const grant = status.grantExpiresAtMs === null ? 'never expires' : 'expires ' + new Date(status.grantExpiresAtMs).toISOString().slice(0, 10)
        return {
          title: status.name ? 'Paired as ' + status.name : 'Paired',
          badge: 'Paired',
          tone: 'done',
          lines: ['The Hub confirmed this machine: its grant ' + grant + '.', open],
          hubPage,
        }
      }
      return {
        title: status.name ? 'Joined as ' + status.name : 'Joined',
        badge: 'Joined',
        tone: 'done',
        lines: [open],
        hubPage,
      }
    }
    case 'bad-ticket':
      return { title: 'Bad link', badge: 'Bad link', tone: 'error', lines: ['The link is invalid, used or expired - ask for a new one'] }
    case 'hub-changed':
      return { title: 'Hub changed', badge: 'Hub changed', tone: 'error', lines: ['This Hub is not the one this machine joined. If that is intended, leave and join again with a new link'] }
    case 'revoked':
      return { title: 'Removed from the Hub', badge: 'Removed', tone: 'error', lines: ['The Hub removed this machine: its device key and the Hub pin were deleted here. To join again, paste a new add-machine link.'] }
    case 'offline':
      return { title: 'Offline', badge: 'Offline', tone: 'warning', lines: ['The Hub cannot be reached; retrying'] }
    case 'stopped':
      return { title: 'Stopped', badge: 'Stopped', tone: 'idle', lines: ['The gate is stopped.'] }
  }
}

/** The dot's tone for the header, from a state alone (the facts a status carries are not needed). */
export function toneOf(state: PluginState | undefined): StateTone {
  return state === undefined ? 'idle' : stateView({ state, hubUrl: '', machineName: '' }).tone
}

/** "123456" as the page prints it big: "123 456"; anything else as it is. */
export function matchCodeText(code: string): string {
  return formatMatchCode(code)
}
