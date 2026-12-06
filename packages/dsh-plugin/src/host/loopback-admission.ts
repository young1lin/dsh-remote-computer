import { loopbackAuth, type LoopbackAuth } from '@dsh-remote-computer/gate'
import type { DshContext, DshLogger } from './dsh-types.js'
import { launchTokenSource } from './launch-token.js'
import { createHeaderProvider, newHeaderSecret } from './private-header.js'
import { GATE_HEADER } from '../shared/status.js'

/** What the plugin does with the gate's credential: hand it to the gate, hide the plugin's own
 * secret from what the gate reports, and register the provider when there is one. */
export interface LoopbackAdmission {
  loopback: LoopbackAuth
  /** The private header's value in the header mode; undefined in the cookie mode. */
  secret?: string
  /** Registers the authentication provider; a no-op in the cookie mode. Returns the disposer. */
  register(): () => Promise<void>
}

/**
 * How DSH admits the gate's loopback requests (owner decision of 2026-12-04).
 *
 * DSH 0.2.3-alpha and later ask their authentication registry: the gate sends a private header
 * minted per process, and the provider registered here answers it with the owner Peer; every
 * other request still goes to DSH's cookie provider.
 *
 * The installed runtime 0.2.2-rc.5 has no registry (measured on a real Host on 2026-12-04:
 * connection.authentication is undefined), so there the gate mints DSH's official cookie from
 * the launch token the connection service hands out in process, as the Rust gate does from the
 * token's file. The token stays in memory, reaches no log and no file, and is read again on
 * every mint; a stale cookie is re-minted once per stream by the gate library.
 */
export function loopbackAdmission(ctx: DshContext, upstream: string, log: DshLogger): LoopbackAdmission {
  const connection = ctx.connection
  const authentication = connection?.authentication
  if (connection && typeof authentication?.register === 'function') {
    const secret = newHeaderSecret()
    const provider = createHeaderProvider({ secret, createPeer: () => connection.createPeer({ principal: { kind: 'owner' } }) })
    return { loopback: loopbackAuth.header(GATE_HEADER, secret), secret, register: () => authentication.register(provider) }
  }
  if (!connection) throw new TypeError('the connection service is required: the gate cannot be admitted without it')
  log.info('this DSH has no authentication registry: the gate authenticates its loopback requests with the official cookie minted from the launch token the connection service hands out')
  return { loopback: loopbackAuth.token(launchTokenSource(connection, upstream), upstream), register: () => async () => {} }
}
