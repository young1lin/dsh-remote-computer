// The real gate library's link parsing and match code, next to the plugin's own Hub address
// forms: the two must normalize a Hub the same way, because both compare the pin.
export { parseJoin, matchCode } from '@dsh-remote-computer/gate'
export { tunnelUrl } from '@dsh-remote-computer/gate/join'
export { tunnelOf, originOf, pinVerdict, formatMatchCode, normalizeMachineName, isPluginState, GATE_STATES, API_BASE, STATUS_PATH, JOIN_PATH, NAME_PATH, LEAVE_PATH, CLIENT_HEADER, GATE_HEADER } from '../../src/shared/status'
