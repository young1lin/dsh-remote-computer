// One HTTP stream: the Hub's open becomes a request to DSH with the rewritten headers and the
// credential, the request body is buffered up to 1 MiB (so a stale answer can be replayed once)
// and streamed beyond that, the answer goes back as head, data within the Hub's credit, end.
// Port of the HTTP path of crates/gate/src/tunnel.rs, including the two findings of its record:
// the inbound pump lives as long as the stream (it keeps granting credit and watching for the
// Hub's close after the body ended), and a close from the Hub aborts the request to DSH.
import { DEFAULT_INITIAL_CREDIT } from '../codec/limits.js'
import { Credit } from '../codec/credit.js'
import type { Frame } from '../codec/frame.js'
import type { OpenRequest } from '../codec/payload.js'
import { AsyncQueue } from '../async-queue.js'
import { downstreamResponseHeaders, requestFraming, responseFraming } from '../headers.js'
import type { RequestBody, UpstreamResponse } from '../upstream.js'
import type { StreamCtx } from './context.js'

/** A request body up to this size is buffered and replayed once after a stale answer; beyond
 * it the body streams and its answer passes as it came (the Rust proxy's limit). */
export const MAX_BUFFERED_BODY = 1 << 20

const HTTP_TOKEN = /^[!#$%&'*+\-.^`|~0-9A-Za-z]+$/

/** What the inbound pump of an HTTP stream tells the response phase. */
export type Event = { type: 'credit'; bytes: number } | { type: 'close'; reason: string }

/** A stream the tunnel registered: its inbound frames and how to abort it. */
export interface LiveStream {
  inbound: AsyncQueue<Frame>
  /** Set when the stream must die now (the tunnel ended, or the Hub closed it). */
  aborted: boolean
  abort(): void
}

/**
 * The one reader of the stream's inbound frames, for the stream's whole life: data goes to the
 * request body (and the window is granted back as it is forwarded), end ends the body, a close
 * from the Hub marks the stream aborted and is reported to the response phase, credit is passed
 * on. Data after end violates the contract: it is counted and dropped so the Hub's window still
 * completes.
 */
export async function pumpRequestBody(stream: LiveStream, id: number, body: AsyncQueue<Uint8Array>, events: AsyncQueue<Event>, ctx: StreamCtx, closed: () => void): Promise<void> {
  const window = new Credit(DEFAULT_INITIAL_CREDIT)
  let ended = false
  for (;;) {
    const frame = await stream.inbound.next()
    if (frame === undefined) break
    switch (frame.type) {
      // The Hub never sends data-more on an HTTP stream; a receiver treats one as data (a body
      // has no message boundary).
      case 'data':
      case 'data-more': {
        const grant = (bytes: number) => {
          window.consume(bytes)
          const amount = window.takeGrant()
          if (amount !== undefined) ctx.send({ type: 'credit', stream: id, bytes: amount })
        }
        if (ended) {
          grant(frame.payload.byteLength)
          break
        }
        body.push(frame.payload)
        grant(frame.payload.byteLength)
        break
      }
      case 'end':
        ended = true
        body.close()
        break
      case 'close': {
        ctx.log.info(`stream ${id} closed by the Hub: ${ctx.closeText(frame.reason)}`)
        stream.abort()
        closed()
        events.push({ type: 'close', reason: ctx.closeText(frame.reason) })
        body.close()
        return
      }
      case 'credit':
        events.push({ type: 'credit', bytes: frame.bytes })
        break
      default:
        break
    }
  }
  body.close()
}

/** Serve one HTTP stream from its open frame until it is over. */
export async function serveHttpStream(ctx: StreamCtx, id: number, request: OpenRequest, stream: LiveStream): Promise<void> {
  if (!HTTP_TOKEN.test(request.method)) {
    ctx.close(id, 'limit', 'the method is not an HTTP token')
    return
  }
  if (!request.path.startsWith('/') || request.path.startsWith('//')) {
    ctx.close(id, 'limit', 'the path is not origin-form')
    return
  }
  const body = new AsyncQueue<Uint8Array>()
  const events = new AsyncQueue<Event>()
  // Resolved by the pump when the Hub closes the stream; the request phase races the upstream
  // answer against this signal (never against the event queue, whose waiters would swallow a
  // credit the response phase needs).
  let signalClosed: () => void = () => {}
  const closedEarly = new Promise<void>((resolve) => {
    signalClosed = resolve
  })
  const pump = pumpRequestBody(stream, id, body, events, ctx, signalClosed)
  stream.abort = () => {
    stream.aborted = true
    response?.destroy()
    controller?.abort()
  }
  // A close from the Hub before DSH answered is handled through the race below; stream.abort is
  // in place from here on so the pump's close path drops whatever DSH has open.
  let response: UpstreamResponse | undefined
  let controller: AbortController | undefined

  // The request body by its framing, as the Rust gate reads it: no content-length and no
  // transfer-encoding means no body (sent at once; the contract sends end right after open
  // anyway); a content-length within the limit is buffered until it is complete or end comes; a
  // chunked body is buffered up to the limit while it lasts, beyond it the rest streams.
  const framing = requestFraming(request.headers)
  const buffered: Uint8Array[] = []
  let size = 0
  let streaming = framing.kind === 'known' && framing.length > MAX_BUFFERED_BODY
  while (!streaming && framing.kind !== 'none') {
    const chunk = await body.next()
    if (chunk === undefined) break
    buffered.push(chunk)
    size += chunk.byteLength
    if (framing.kind === 'known' && size >= framing.length) break
    if (size > MAX_BUFFERED_BODY) streaming = true
  }
  let requestBody: RequestBody
  if (!streaming) {
    requestBody = { kind: 'buffered', bytes: concat(buffered) }
  } else {
    controller = new AbortController()
    requestBody = {
      kind: 'stream',
      abort: controller,
      source: (async function* () {
        for (const chunk of buffered) yield chunk
        for (;;) {
          const next = await body.next()
          if (next === undefined) {
            if (stream.aborted) throw new Error('the stream was closed before the request body was complete')
            return
          }
          yield next
        }
      })(),
    }
  }
  const pending = ctx.upstream.request(request.method, request.path, request.headers, requestBody)
  pending.then(
    (answer) => {
      // The Hub closed while DSH was answering: the answer is dropped when it comes.
      if (stream.aborted) answer.destroy()
    },
    () => {},
  )
  const first = await Promise.race([pending.then(() => 'answered', () => 'failed'), closedEarly.then(() => 'closed')])
  if (first === 'closed') {
    ctx.log.info(`stream ${id} was closed by the Hub before DSH answered`)
    return
  }
  try {
    response = await pending
  } catch (error) {
    if (stream.aborted) return
    ctx.close(id, 'upstream_error', 'DSH could not be reached: ' + ((error as Error).message ?? String(error)))
    return
  }
  await relayResponse(ctx, id, response, events, stream)
  await pump.catch(() => {})
}

/** The response phase: head, then data within the credit the Hub grants, then end; a close from
 * the Hub or an upstream error ends it. */
async function relayResponse(ctx: StreamCtx, id: number, response: UpstreamResponse, events: AsyncQueue<Event>, stream: LiveStream): Promise<void> {
  if (stream.aborted) {
    response.destroy()
    return
  }
  const headers = downstreamResponseHeaders(response.headers)
  const framing = responseFraming(response.headers)
  // The Hub keeps content-length when present and streams exactly that many bytes.
  if (framing.kind === 'known') headers.push(['content-length', String(framing.length)])
  if (!ctx.send({ type: 'head', stream: id, head: { status: response.status, headers } })) {
    response.destroy()
    return
  }
  const window = new Credit(DEFAULT_INITIAL_CREDIT)
  const maxData = ctx.limits.maxDataBytes
  let failure: string | undefined
  try {
    for await (const chunk of response.body) {
      if (stream.aborted) {
        response.destroy()
        return
      }
      let rest = chunk
      while (rest.byteLength > 0) {
        // No credit left: wait for the Hub's grant (or its close) before the next piece.
        if (window.available === 0 && !(await waitForCredit(events, window, stream))) {
          response.destroy()
          return
        }
        if (stream.aborted) {
          response.destroy()
          return
        }
        const take = Math.min(rest.byteLength, maxData, window.available)
        window.consume(take)
        if (!ctx.send({ type: 'data', stream: id, text: false, payload: rest.subarray(0, take) })) {
          response.destroy()
          return
        }
        rest = rest.subarray(take)
      }
    }
  } catch (error) {
    failure = (error as Error).message
  }
  if (stream.aborted) {
    response.destroy()
    return
  }
  if (failure !== undefined) {
    ctx.log.warn(`stream ${id}: DSH failed mid-body: ${failure}`)
    ctx.close(id, 'upstream_error', 'DSH failed after its head')
    return
  }
  ctx.send({ type: 'end', stream: id })
}

/** Wait for credit; false when the Hub closed the stream or the tunnel is gone. */
async function waitForCredit(events: AsyncQueue<Event>, window: Credit, stream: LiveStream): Promise<boolean> {
  for (;;) {
    const event = await events.next()
    if (event === undefined || event.type === 'close') return false
    if (window.grant(event.bytes) !== undefined) return false
    if (window.available > 0) return true
    void stream
  }
}

function concat(parts: Uint8Array[]): Uint8Array {
  const whole = new Uint8Array(parts.reduce((sum, part) => sum + part.byteLength, 0))
  let at = 0
  for (const part of parts) {
    whole.set(part, at)
    at += part.byteLength
  }
  return whole
}
