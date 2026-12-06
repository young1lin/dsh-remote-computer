import { parseJoin } from '@dsh-remote-computer/gate'
import type { IncomingMessage, ServerResponse } from 'node:http'
import { CLIENT_HEADER, CONFIRM_HUB_FIELD, JOIN_PATH, LEAVE_PATH, NAME_PATH, normalizeMachineName, originOf, STATUS_PATH, tunnelOf } from '../shared/status.js'
import type { DshLogger, WebServerService } from './dsh-types.js'
import { configuredOrJoinedHub, type GateService } from './gate-service.js'
import type { StatusModel } from './status.js'
import type { PluginFiles } from './state-files.js'

/** Body limit of the three POSTs (a pasted link with prose around it fits easily). */
const BODY_LIMIT = 8192

/** A refusal with its HTTP status and, when it has them, more fields of its answer; any other error of a route is a 500. */
export class RouteError extends Error {
  constructor(readonly status: number, message: string, readonly fields: Record<string, unknown> = {}) {
    super(message)
  }
}

export interface RoutesOptions {
  web: WebServerService
  status: StatusModel
  gate: GateService
  files: PluginFiles
  /** The row config, re-applied by the join and name routes when they restart the gate. */
  config: { hubUrl: string; machineName: string }
  log: DshLogger
}

function sendJson(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' })
  res.end(JSON.stringify(body))
}

/**
 * The page's own gate on its routes, on top of the web server's cookie and Origin checks:
 * the marker header must be there, and a browser Origin, when sent, must be this server's
 * own http or https authority. A cross-site page cannot drive the gate through the browser.
 */
export function sameOriginCall(headers: Record<string, string | string[] | undefined>): boolean {
  if (headers[CLIENT_HEADER] !== '1') return false
  const origin = headers['origin']
  if (origin === undefined) return true
  const host = headers['host']
  if (typeof origin !== 'string' || typeof host !== 'string' || !host) return false
  const scheme = origin.startsWith('https:') ? 'https://' : 'http://'
  return origin === scheme + host
}

/** Read a small JSON body; a body over the limit is refused without reading it whole. The request is answered at most once. */
function readJsonBody(req: IncomingMessage, res: ServerResponse, onBody: (value: unknown) => void): void {
  const chunks: Buffer[] = []
  let size = 0
  let answered = false
  const refuse = (status: number, message: string): void => {
    if (answered) return
    answered = true
    sendJson(res, status, { error: message })
  }
  req.on('data', (chunk: Buffer) => {
    size += chunk.length
    if (size <= BODY_LIMIT) chunks.push(chunk)
  })
  req.on('end', () => {
    if (size > BODY_LIMIT) {
      refuse(413, 'body too large')
      return
    }
    let body: unknown
    try {
      body = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}') as unknown
    } catch {
      refuse(400, 'invalid json')
      return
    }
    // From here the route answers, whatever it throws.
    answered = true
    onBody(body)
  })
  // An error after the body was handed on is not ours to answer: the route is already answering.
  req.on('error', () => refuse(400, 'the body could not be read'))
}

function field(body: unknown, name: string): unknown {
  return body !== null && typeof body === 'object' ? (body as Record<string, unknown>)[name] : undefined
}

/**
 * Mount the four routes (auth 'required': the web server admits a live Peer first):
 *   GET  STATUS_PATH            -> 200 { state, detail?, machineId?, name?, matchCode?, hubUrl, hubOrigin?, machineName, pinnedHubWs? }
 *   POST JOIN_PATH   { link, hubOrigin? }
 *                              -> 200 the status; 400 when the text is not an add-machine link or a ticket,
 *                                 or names another Hub than the configured one; 409 { error, confirmHub }
 *                                 until hubOrigin names the Hub the join would dial (the page asks first)
 *   POST NAME_PATH   { name }   -> 200 the status; 400 for a name the Hub would not accept
 *   POST LEAVE_PATH             -> 200 the status (state 'idle'; the Hub is told first, then the files go)
 * The ticket is never echoed: the join route answers the status and nothing else.
 */
export function mountRoutes(options: RoutesOptions): () => void {
  const disposers: (() => void)[] = []
  // The answer is computed inside the promise, so a route that throws synchronously is a refusal like a rejected one.
  const respond = (res: ServerResponse, answer: () => unknown | Promise<unknown>): void => {
    Promise.resolve().then(answer).then(
      (value) => sendJson(res, 200, value),
      (error: unknown) => {
        const status = error instanceof RouteError ? error.status : 500
        if (status === 500) options.log.error('route failed: ' + String((error as Error)?.message ?? error))
        sendJson(res, status, { ...(error instanceof RouteError ? error.fields : {}), error: String((error as Error)?.message ?? error) })
      },
    )
  }
  const route = (method: 'GET' | 'POST', path: string, answer: (body: unknown) => unknown | Promise<unknown>): void => {
    disposers.push(
      options.web.register({
        kind: 'exact',
        path,
        auth: 'required',
        handler: (req, res) => {
          if (!sameOriginCall(req.headers)) {
            sendJson(res, 403, { error: 'forbidden' })
            return
          }
          if ((req.method ?? 'GET') !== method) {
            sendJson(res, 405, { error: method + ' only' })
            return
          }
          if (method === 'GET') {
            respond(res, () => answer(undefined))
            return
          }
          readJsonBody(req, res, (body) => respond(res, () => answer(body)))
        },
      }),
    )
  }
  const reconfigure = async (): Promise<unknown> => {
    await options.gate.configure(options.config)
    return options.status.snapshot()
  }

  route('GET', STATUS_PATH, () => options.status.snapshot())
  route('POST', JOIN_PATH, async (body) => {
    const link = field(body, 'link')
    if (typeof link !== 'string' || !link.trim()) throw new RouteError(400, 'paste the add-machine link from your Hub')
    let parsed: ReturnType<typeof parseJoin>
    try {
      parsed = parseJoin(link)
    } catch (error) {
      throw new RouteError(400, String((error as Error)?.message ?? error))
    }
    // Q6 of the 2026-12-04 flow review: the Hub a join dials gets owner control of this DSH, so
    // a link for another Hub than the configured one is refused, and the person is shown the
    // Hub's origin before anything is saved; the second call carries it back.
    const configured = options.config.hubUrl.trim()
    if (configured && parsed.hubWs !== undefined && tunnelOf(configured) !== tunnelOf(parsed.hubWs)) {
      throw new RouteError(400, 'this link is for the Hub at ' + (originOf(parsed.hubWs) ?? parsed.hubWs) + ', but this machine is set to the Hub at ' + (originOf(configured) ?? configured) + ' (hubUrl of the plugin row in the profile cordis.patch.yml): ask that Hub for a link, or change the setting')
    }
    const target = originOf(parsed.hubWs ?? configuredOrJoinedHub(options.config.hubUrl, options.files))
    if (target !== undefined && field(body, 'hubOrigin') !== target) {
      throw new RouteError(409, 'confirm the Hub at ' + target + ' before joining it: it gets full control of this DSH', { [CONFIRM_HUB_FIELD]: target })
    }
    options.files.writePendingJoin({ ticket: parsed.ticket, ...(parsed.hubWs === undefined ? {} : { hubWs: parsed.hubWs }), savedAt: Date.now() })
    options.log.info('join link saved' + (parsed.hubWs === undefined ? ' (a bare ticket)' : ' for ' + parsed.hubWs) + '; restarting the gate')
    return reconfigure()
  })
  route('POST', NAME_PATH, async (body) => {
    const name = normalizeMachineName(field(body, 'name'))
    if (name === undefined) throw new RouteError(400, 'the name must be 1-60 characters without control characters')
    options.files.updateMachine({ name })
    options.log.info('machine renamed to ' + JSON.stringify(name) + '; restarting the gate')
    return reconfigure()
  })
  route('POST', LEAVE_PATH, async () => {
    await options.gate.leave(options.config.hubUrl)
    options.files.leave()
    options.status.set({ machineId: undefined, matchCode: undefined, pinnedHubWs: undefined })
    options.log.info('left the Hub: the device key, the Hub pin and the pending link were deleted')
    return options.status.snapshot()
  })
  options.log.info('routes mounted under ' + STATUS_PATH.slice(0, -'/status'.length))
  return () => {
    for (const dispose of disposers.splice(0).reverse()) {
      try {
        dispose()
      } catch {
        /* already disposed */
      }
    }
  }
}
