import { CLIENT_HEADER, CONFIRM_HUB_FIELD, JOIN_PATH, LEAVE_PATH, NAME_PATH, STATUS_PATH, isPluginState, type StatusDocument } from '../shared/status'

/** The join route asks the page to name the Hub to the person first: `hubOrigin` is the origin to show and send back. */
export class HubConfirmation extends Error {
  constructor(readonly hubOrigin: string, message: string) {
    super(message)
  }
}

function isRevokedAccess(value: unknown): boolean {
  if (value === null || typeof value !== 'object') return false
  const record = value as Record<string, unknown>
  return typeof record['account'] === 'string' && typeof record['name'] === 'string' && typeof record['at'] === 'number'
}

/** A document the Host answered that the page can read (the state is one it knows). */
export function isStatusDocument(value: unknown): value is StatusDocument {
  if (value === null || typeof value !== 'object') return false
  const record = value as Record<string, unknown>
  const grant = record['grantExpiresAtMs']
  const revoked = record['revokedAccess']
  return (
    isPluginState(record['state']) &&
    typeof record['hubUrl'] === 'string' &&
    typeof record['machineName'] === 'string' &&
    (grant === undefined || grant === null || typeof grant === 'number') &&
    (revoked === undefined || (Array.isArray(revoked) && revoked.every(isRevokedAccess)))
  )
}

/** Read a JSON answer; a non-2xx answer becomes an Error carrying the route's reason. */
async function readJson(response: Response, fallback: string): Promise<unknown> {
  let body: unknown = undefined
  try {
    body = await response.json()
  } catch {
    body = undefined
  }
  if (!response.ok) {
    const record = body !== null && typeof body === 'object' ? (body as Record<string, unknown>) : {}
    const reason = record['error']
    const message = typeof reason === 'string' && reason ? reason : fallback + ' (HTTP ' + response.status + ')'
    const hub = record[CONFIRM_HUB_FIELD]
    if (response.status === 409 && typeof hub === 'string' && hub) throw new HubConfirmation(hub, message)
    throw new Error(message)
  }
  return body
}

/**
 * The URL of one of the page's routes. The page is not always served from the root: a Hub relays
 * the DSH page at `/m/<machine-id>/`, where a path from the root is the Hub's own and answers 404.
 * So the path counts from the page's base, as DSH's own client counts; without a document (a test,
 * a script) the path is the URL.
 */
export function routeUrl(path: string, base: string | undefined = typeof document === 'undefined' ? undefined : document.baseURI): string {
  return base === undefined ? path : new URL(path.replace(/^\//, ''), base).href
}

/** GET the status document; the marker header is the page's own gate on the Host's routes. */
export async function fetchStatus(fetchImpl: typeof fetch = (input, init) => globalThis.fetch(input, init)): Promise<StatusDocument> {
  const response = await fetchImpl(routeUrl(STATUS_PATH), { headers: { [CLIENT_HEADER]: '1' }, cache: 'no-store' })
  const body = await readJson(response, 'the status could not be read')
  if (!isStatusDocument(body)) throw new Error('the Host answered a status the page cannot read')
  return body
}

/**
 * POST a JSON body to one of the three action routes; the answer is the new status document. The
 * join route throws HubConfirmation until the body names the Hub it dials.
 */
export async function postAction(path: typeof JOIN_PATH | typeof NAME_PATH | typeof LEAVE_PATH, body: unknown, fetchImpl: typeof fetch = (input, init) => globalThis.fetch(input, init)): Promise<StatusDocument> {
  const response = await fetchImpl(routeUrl(path), { method: 'POST', headers: { 'content-type': 'application/json', [CLIENT_HEADER]: '1' }, body: JSON.stringify(body) })
  const name = path.endsWith('/join') ? 'the link was not accepted' : path.endsWith('/name') ? 'the name was not saved' : 'the Hub was not left'
  const answered = await readJson(response, name)
  if (!isStatusDocument(answered)) throw new Error('the Host answered a status the page cannot read')
  return answered
}
