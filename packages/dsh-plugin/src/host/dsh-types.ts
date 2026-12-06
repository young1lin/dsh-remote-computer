/**
 * Hand-written typing of the DSH Host surface this plugin touches: the installed runtime
 * 0.2.2-rc.5 and the harness checkout 0.2.3-alpha.3, which differ on the authentication
 * registry. The runtime packages are never imported (scripts/bundle-plugin.mjs keeps them
 * external), so their types are summarized here; every fact cites the file it was read from,
 * relative to the installation's node_modules/@deepseek-ai/ or the harness checkout's packages/.
 */
import type { IncomingMessage, ServerResponse } from 'node:http'

export interface DshLogger {
  info(...args: unknown[]): void
  warn(...args: unknown[]): void
  error(...args: unknown[]): void
  debug(...args: unknown[]): void
}

/** dsh-typert-protocol: PeerScope (the Peer every admitted request speaks for). */
export interface PeerScope {
  id: string
  ctx: unknown
  principal: unknown
  signal: AbortSignal
  dispose(): void
}

/** packages/client/connection/src/rpc.ts:98-108: HTTP request facts consumed by authentication. */
export interface ConnectionTrustRequest {
  /** The headers of either carrier: a Fetch Headers, or the node:http record (lower-cased names). */
  readonly headers: Headers | Readonly<Record<string, string | readonly string[] | undefined>>
  readonly signal?: AbortSignal | undefined
  /** The Node carrier's disconnection state. */
  readonly socket?: { readonly destroyed: boolean } | undefined
  readonly method?: string | undefined
  readonly url?: string | undefined
}

/** rpc.ts:111-118 (the harness checkout 0.2.3-alpha.3): a credential verifier; undefined hands
 * the request to the next provider. */
export interface AuthenticationProvider {
  authenticate(request: ConnectionTrustRequest): PeerScope | undefined
}

/** packages/client/connection/src/authentication.ts:27-34 (the harness checkout 0.2.3-alpha.3):
 * register() returns the disposer withdrawing the registration. */
export interface ConnectionAuthentication {
  register(provider: AuthenticationProvider): () => Promise<void>
}

/** dsh-typert-protocol HostConnection: createPeer({ principal }). `authentication` exists from the
 * harness checkout 0.2.3-alpha.3 on (rpc.ts:66-71); the installed runtime 0.2.2-rc.5 has none
 * (dsh-client-connection/lib/index.js: the members of HostConnectionService), so it is optional.
 * authenticatedUrl(baseUrl) (lib/index.js:440) is the listener's URL carrying this process's
 * launch token as its `token` parameter. */
export interface ConnectionService {
  createPeer(options: { principal: unknown }): PeerScope
  readonly authentication?: ConnectionAuthentication | undefined
  authenticatedUrl(baseUrl: string): string
}

/**
 * dsh-host-webserver/lib/types/index.d.ts:79-113: a route defaults to auth 'required' (a live
 * Peer the connection service admits); the handler owns the response; register() returns the
 * disposer. getOrigin() (:255-261) is the loopback URL the gate relays to.
 */
export interface WebServerService {
  register(route: { kind: 'exact' | 'prefix'; path: string; handler: (req: IncomingMessage, res: ServerResponse, peer?: unknown) => void | Promise<void>; auth?: 'anonymous' | 'required' | 'deny' }): () => void
  getOrigin(): string
}

/** dsh-app-boot/lib/types/profile-context.d.ts (ProfileContext; home is the profile's data directory). */
export interface ProfileContext {
  name: string
  dir: string
  cwd: string
  home: string
  installAnchor?: string
}

/**
 * cordis lib/types/fiber.d.ts: the fiber an entry runs (state: FiberState, :67-73 and :108;
 * await() :202; restart() :209; dispose() as the auto directory picker calls it).
 */
export interface LoaderFiber {
  readonly state: number
  await(): Promise<unknown>
  restart(): Promise<void>
  dispose(): unknown
}

/** cordis-plugin-loader src/config/entry.ts:10-60: an entry, its options, its fiber and, for an Include, its own tree. */
export interface LoaderEntry {
  readonly options: { readonly id: string; readonly name: string }
  readonly fiber?: LoaderFiber | undefined
  readonly subtree?: { readonly store: Record<string, LoaderEntry> } | undefined
}

/**
 * cordis-plugin-loader src/config/tree.ts:95-142 and src/index.ts:179-181: the `loader` service is
 * the root tree, kept in memory (its commit is a no-op); create() mounts a root entry and returns
 * its id, remove() stops one, resolve() finds one by id.
 */
export interface LoaderService {
  readonly store: Record<string, LoaderEntry>
  create(options: { name: string }): Promise<string>
  remove(id: string): void
  resolve(id: string): LoaderEntry
}

export interface DshContext {
  logger(name?: string): DshLogger
  /** cordis lib/types/fiber.d.ts: the effect body returns its disposer (sync or awaited); it runs when the plugin is re-applied or unloaded. */
  effect(execute: () => void | (() => void | Promise<void>), label?: string): unknown
  /** cordis lib/types/reflect.d.ts:7: read a service without the inject requirement (strict: only an active provider). */
  get(name: string, strict?: boolean): unknown
  /**
   * cordis lib/types/events.d.ts:88: listen to an event for the plugin's life; the result removes
   * the listener. The plugin listens to `loader/volatile-update` (cordis-plugin-loader
   * src/config/entry.ts:190-193: emitted to this plugin's own fiber with the changed paths).
   */
  on(name: string, listener: (...args: unknown[]) => unknown): () => boolean
  connection: ConnectionService
  profileContext?: ProfileContext
}
