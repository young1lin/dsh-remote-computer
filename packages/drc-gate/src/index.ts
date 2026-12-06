// @dsh-remote-computer/gate: the page-tunnel/0 gate as a library for the DSH plugin. This is the
// whole public surface (the contract with packages/dsh-plugin); everything under src/ is internal.
export { startGate, parseJoin } from './gate.js'
export type { AccessRevokedInfo, GateEvents, GateHandle, GateOptions, GateState, RevokeOutcome } from './gate.js'
export { matchCode } from './match-code.js'
export { HELLO_ROOM } from './tunnel.js'
export { loopbackAuth } from './loopback-auth.js'
export type { LoopbackAuth } from './loopback-auth.js'
