/**
 * The plugin's own small vocabulary, shared by the Host half, the page and the tests: the route
 * paths, the two private header names, the status document the page polls, the Hub address
 * forms and the Hub pin comparison. Pure functions only (no Node, no React, no import of the
 * gate library), so both tsconfigs and the node:test bundles take it unchanged.
 */

/** Prefix of the four routes the Host half mounts on the DSH web server. */
export const API_BASE = '/api/dsh-remote-computer'
export const STATUS_PATH = API_BASE + '/status'
export const JOIN_PATH = API_BASE + '/join'
export const NAME_PATH = API_BASE + '/name'
export const LEAVE_PATH = API_BASE + '/leave'

/**
 * The page's marker on every call to these routes (`x-dsh-remote-computer: 1`): the Host half
 * refuses a call without it, so a cross-site page cannot drive the gate through the browser.
 */
export const CLIENT_HEADER = 'x-dsh-remote-computer'

/**
 * The gate's private credential on its loopback requests to this DSH. The Host half's
 * authentication provider answers it with the owner Peer and nothing else does; the value is
 * minted per process and never leaves it.
 */
export const GATE_HEADER = 'x-dsh-remote-computer-gate'

/**
 * The gate library's states, mirrored here so the page needs no import of it; the Host half
 * checks that the library's own union agrees (src/host/gate-service.ts).
 */
export const GATE_STATES = ['idle', 'connecting', 'joined', 'bad-ticket', 'hub-changed', 'revoked', 'offline', 'stopped'] as const
export type GateState = (typeof GATE_STATES)[number]

/** What the page shows: the gate's state, or the one fact the gate cannot express (no web server on this DSH). */
export type PluginState = GateState | 'no-web-server'

export function isGateState(value: unknown): value is GateState {
  return typeof value === 'string' && (GATE_STATES as readonly string[]).includes(value)
}

export function isPluginState(value: unknown): value is PluginState {
  return value === 'no-web-server' || isGateState(value)
}

/** What GET STATUS_PATH answers: the gate's state plus the few facts the page needs to explain it. No secret is ever in it. */
export interface StatusDocument {
  state: PluginState
  /** The gate's reason for the state, when it gave one (never the ticket, the header value or a key). */
  detail?: string
  /** The device id the Hub knows this machine by (after the first join in this process). */
  machineId?: string
  /** The name announced to the Hub (the configured one, else the saved runtime name, else the host name). */
  name?: string
  /** The six-digit matching code of the link being joined, shown until the Hub has it too. */
  matchCode?: string
  /** The Hub address the gate uses ('' when none is known). */
  hubUrl: string
  /** The http(s) origin of that Hub, when the address names one: where its /machines page lives. */
  hubOrigin?: string
  /** The name set in the plugin row's configuration (the profile's cordis.patch.yml; '' when the row leaves it to the page). */
  machineName: string
  /** The /tunnel URL of the Hub this machine joined (the pin), while it has one. */
  pinnedHubWs?: string
  /**
   * Present once the Hub confirmed this machine's join in the current gate run (its
   * machine-confirmed frame): the epoch ms the grant expires at, or null when it never does.
   * Absent while a fresh join waits for the Hub to confirm the matching code, and when this
   * process joined with no link (a restart): the Hub reports a confirmation only to a join.
   */
  grantExpiresAtMs?: number | null
  /**
   * The Hub's access-revoked notices of this process, oldest first and at most
   * REVOKED_ACCESS_MAX: an account (its id on the Hub and its display name) lost its access
   * to this machine at `at` (epoch ms). Cleared by Leave.
   */
  revokedAccess?: RevokedAccess[]
  /** What serves a workspace folder pick on this Host (host/folder-picker.ts); absent before the plugin decided. */
  folderPicker?: FolderPickerState
}

/**
 * What serves a workspace folder pick on this Host, as the status reports it:
 * - `pending`: waiting for DSH's own picker to be mounted;
 * - `in-page`: the in-page folder browser (the plugin's swap, or DSH chose it itself);
 * - `dsh`: left to DSH (the row's switch is off);
 * - `not-found`: no picker of DSH's adaptive entry was found (another composition or DSH version), left as it is;
 * - `failed`: the swap failed and DSH's own picker was put back.
 */
export const FOLDER_PICKER_STATES = ['pending', 'in-page', 'dsh', 'not-found', 'failed'] as const
export type FolderPickerState = (typeof FOLDER_PICKER_STATES)[number]

export function isFolderPickerState(value: unknown): value is FolderPickerState {
  return typeof value === 'string' && (FOLDER_PICKER_STATES as readonly string[]).includes(value)
}

/** One access-revoked notice as the page lists it. */
export interface RevokedAccess {
  account: string
  name: string
  at: number
}

/** How many access-revoked notices the status keeps. */
export const REVOKED_ACCESS_MAX = 20

/**
 * The join route's refusal that asks the page to name the Hub to the person first (409, with
 * this field holding the Hub's origin): the second call carries `hubOrigin` with that origin.
 */
export const CONFIRM_HUB_FIELD = 'confirmHub'

/** Whether the page must ask for the code's confirmation: joined on a link whose code the Hub has not confirmed yet. */
export function waitingForConfirmation(status: Pick<StatusDocument, 'state' | 'matchCode' | 'grantExpiresAtMs'>): boolean {
  return status.state === 'joined' && !!status.matchCode && status.grantExpiresAtMs === undefined
}

/** The pin the plugin writes after a successful join: the Hub this machine belongs to. */
export interface HubPin {
  /** The /tunnel URL of the Hub (wss://hub/tunnel). */
  hubWs: string
  /** The http(s) origin of the Hub, for the page link. */
  origin: string
  pinnedAt?: number
  /** A Hub signing key id, once the Hub has one (the gate library's field; unused today). */
  hubKeyId?: string
}

/** A parsed Hub address: the host (with its port), its hostname, and whether it is the secure scheme. */
interface HubAddress {
  secure: boolean
  host: string
  hostname: string
}

/**
 * The Hub named by a text: ws://, wss://, http:// or https:// followed by an authority. The path,
 * query and fragment of an add-machine URL are ignored (only its Hub matters); a bare ticket
 * names no Hub. The authority is canonicalized through URL parsing (case, default port).
 */
function parseHub(text: string): HubAddress | undefined {
  const match = /^(wss?|https?):\/\/([^\/?#]+)/i.exec(text.trim())
  if (match === null) return undefined
  const scheme = match[1] ?? ''
  const authority = match[2] ?? ''
  let host: string
  let hostname: string
  try {
    const url = new URL(scheme + '://' + authority)
    if (url.host === '' || url.username !== '' || url.password !== '') return undefined
    host = url.host
    hostname = url.hostname
  } catch {
    return undefined
  }
  const lower = scheme.toLowerCase()
  return { secure: lower === 'wss' || lower === 'https', host, hostname }
}

/** Whether a hostname names this machine: localhost, 127.0.0.0/8 or ::1 (the gate library's isLoopbackHost). */
function isLoopbackHost(hostname: string): boolean {
  const host = hostname.toLowerCase().replace(/^\[|\]$/g, '')
  return host === 'localhost' || host === '::1' || /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(host)
}

/**
 * Why the plugin will not dial the Hub an address names, or undefined when it may (a text that
 * names no Hub is the callers' own refusal). A Hub on another machine is reached over TLS only
 * (2026-12-05): the tunnel gives the Hub control of this DSH, and the relayed pages carry the
 * browser's session; ws:// and http:// stay for a Hub on this machine.
 */
export function plainTextHub(hub: string): string | undefined {
  const parsed = parseHub(hub)
  if (parsed === undefined || parsed.secure || isLoopbackHost(parsed.hostname)) return undefined
  return 'the Hub at ' + parsed.host + ' is on another machine, so it is reached over TLS only: use its https:// or wss:// address'
}

/** The /tunnel URL of the Hub an address names, or undefined when the text names no Hub. */
export function tunnelOf(hub: string): string | undefined {
  const parsed = parseHub(hub)
  return parsed === undefined ? undefined : (parsed.secure ? 'wss://' : 'ws://') + parsed.host + '/tunnel'
}

/** The http(s) origin of the Hub an address names (where its pages live), or undefined when the text names no Hub. */
export function originOf(hub: string): string | undefined {
  const parsed = parseHub(hub)
  return parsed === undefined ? undefined : (parsed.secure ? 'https://' : 'http://') + parsed.host
}

/**
 * Whether the Hub an address names is the one this machine joined. A machine without a pin
 * belongs to no Hub yet ('none': it connects wherever it is told, the Rust gate flow); an
 * address that names no Hub cannot contradict the pin; anything else must match it exactly.
 */
export type PinVerdict = 'none' | 'ok' | 'changed'

export function pinVerdict(pin: HubPin | undefined, hub: string): PinVerdict {
  if (pin === undefined || !pin.hubWs) return 'none'
  const tunnel = tunnelOf(hub)
  if (tunnel === undefined) return 'none'
  return tunnel === pin.hubWs ? 'ok' : 'changed'
}

/** "123456" as a person reads it: "123 456". Anything else passes through unchanged. */
export function formatMatchCode(code: string): string {
  return /^\d{6}$/.test(code) ? code.slice(0, 3) + ' ' + code.slice(3) : code
}

/** Longest name announced to the Hub. */
export const MACHINE_NAME_MAX = 60

/**
 * A name as it may be announced: trimmed, 1..MACHINE_NAME_MAX characters, no control characters.
 * Returns undefined when the name is not acceptable.
 */
export function normalizeMachineName(raw: unknown): string | undefined {
  if (typeof raw !== 'string') return undefined
  const name = raw.trim()
  if (!name || name.length > MACHINE_NAME_MAX) return undefined
  for (const ch of name) {
    const code = ch.codePointAt(0) ?? 0
    if (code < 0x20 || code === 0x7f) return undefined
  }
  return name
}
