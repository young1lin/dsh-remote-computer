import type { ConnectionService } from './dsh-types.js'

/** The token source the gate library's loopbackAuth.token() reads (packages/drc-gate/src/loopback-auth.ts). */
export interface LaunchTokenSource {
  token(): Promise<string>
}

/**
 * The launch token as the connection service hands it to a plugin in process:
 * authenticatedUrl(origin) returns the listener's URL with the process token as its `token`
 * parameter. The token is read again on every call, exists in memory for the cookie mint only,
 * and reaches no file and no log (the gate library's redactor hides it from every line).
 */
export function launchTokenSource(connection: Pick<ConnectionService, 'authenticatedUrl'>, origin: string): LaunchTokenSource {
  return {
    async token() {
      const token = new URL(connection.authenticatedUrl(origin)).searchParams.get('token')
      if (!token) throw new Error('the connection service named no launch token')
      return token
    },
  }
}
