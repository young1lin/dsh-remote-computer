// One WebSocket stream: the open (an upgrade: websocket header) dials DSH with the browser's key,
// the credential and no extension; DSH's 101 becomes the head; messages travel both ways as data
// frames under the credit; every ending closes the stream exactly once. Port of the WebSocket path
// of crates/gate/src/tunnel.rs. Protocol-level ping and pong are answered on the DSH socket
// itself (upstream.ts), so they never travel on the tunnel.
import { DEFAULT_INITIAL_CREDIT } from '../codec/limits.js'
import { Credit } from '../codec/credit.js'
import type { Frame } from '../codec/frame.js'
import type { OpenRequest } from '../codec/payload.js'
import { downstreamResponseHeaders, upgradeResponseHeaders } from '../headers.js'
import { UpstreamError, WsRefused, type DshEvent, type DshWebSocket } from '../upstream.js'
import type { LiveStream } from './http.js'
import type { StreamCtx } from './context.js'

const utf8 = new TextDecoder('utf-8', { fatal: true })

type Outcome =
  | { kind: 'dsh-closed'; reason: string }
  | { kind: 'dsh-failed'; reason: string }
  | { kind: 'browser-finished' }
  | { kind: 'hub-closed' }
  | { kind: 'bad-text' }
  | { kind: 'message-too-large'; limit: number }
  | { kind: 'gone'; reason: string }

/** The close the Hub gets for an outcome; none when the Hub closed the stream or the tunnel is gone. */
function closeOf(outcome: Outcome): { code: 'aborted' | 'upstream_error' | 'limit'; message: string } | undefined {
  switch (outcome.kind) {
    case 'dsh-closed':
      return { code: 'aborted', message: outcome.reason }
    case 'dsh-failed':
      return { code: 'upstream_error', message: outcome.reason }
    case 'browser-finished':
      return { code: 'aborted', message: 'the browser side finished' }
    case 'bad-text':
      return { code: 'aborted', message: 'a text frame from the browser side was not UTF-8' }
    case 'message-too-large':
      return { code: 'limit', message: `a WebSocket message of ${outcome.limit} bytes or more` }
    default:
      return undefined
  }
}

export async function serveWebSocketStream(ctx: StreamCtx, id: number, request: OpenRequest, stream: LiveStream): Promise<void> {
  let socket: DshWebSocket
  try {
    socket = await ctx.upstream.websocket(request.path, request.headers)
  } catch (error) {
    if (stream.aborted) return
    if (error instanceof WsRefused) {
      // A refused upgrade relays DSH's answer as the head, then the stream ends.
      const sent = ctx.send({ type: 'head', stream: id, head: { status: error.status, headers: downstreamResponseHeaders(error.headers) } })
      if (sent) ctx.send({ type: 'end', stream: id })
      return
    }
    const reason = error instanceof UpstreamError ? error.message : (error as Error).message
    ctx.close(id, 'upstream_error', 'the WebSocket dial to DSH failed: ' + reason)
    return
  }
  if (stream.aborted) {
    socket.close()
    return
  }
  stream.abort = () => {
    stream.aborted = true
    socket.close()
  }
  if (!ctx.send({ type: 'head', stream: id, head: { status: 101, headers: upgradeResponseHeaders(socket.response.headers) } })) {
    socket.close()
    return
  }
  const outcome = await relay(ctx, id, socket, stream)
  // DSH's side closes in every case.
  socket.close()
  const close = closeOf(outcome)
  if (close) {
    ctx.log.info(`websocket stream ${id} ended: ${close.message}`)
    ctx.close(id, close.code, close.message)
  } else {
    ctx.log.info(`websocket stream ${id} ended: ${outcome.kind === 'gone' ? outcome.reason : outcome.kind}`)
  }
}

/** Both ways until one side ends the stream. Reads on both sides are kept, so a side that lost a
 * race is not read twice. */
async function relay(ctx: StreamCtx, id: number, socket: DshWebSocket, stream: LiveStream): Promise<Outcome> {
  const dsh = socket.events()[Symbol.asyncIterator]()
  const outbound = new Credit(DEFAULT_INITIAL_CREDIT)
  const inboundWindow = new Credit(DEFAULT_INITIAL_CREDIT)
  const maxData = ctx.limits.maxDataBytes
  // A message larger than one frame travels as data-more pieces closed by one data frame, but
  // only to a Hub that announced maxMessageBytes: an older Hub closes the whole tunnel on the
  // unknown type. With no announcement a message is never split; it waits for enough credit to
  // go as one frame (the contract, 2026-12-07).
  const maxMessage = ctx.maxMessageBytes
  const gone: Outcome = { kind: 'gone', reason: 'the tunnel is gone' }
  let pending: { payload: Uint8Array; text: boolean; at: number } | undefined
  let dshNext: Promise<IteratorResult<DshEvent>> | undefined
  let hubNext: Promise<Frame | undefined> | undefined
  const fromHub = async (): Promise<Outcome | undefined> => {
    hubNext ??= stream.inbound.next()
    const frame = await hubNext
    hubNext = undefined
    if (frame === undefined) return gone
    return inboundToDsh(ctx, id, socket, frame, inboundWindow, outbound)
  }
  for (;;) {
    if (pending) {
      const whole = pending.payload.byteLength
      if (whole > maxMessageCap(maxData, maxMessage)) {
        ctx.log.warn(`websocket stream ${id}: a message of ${whole} bytes is over the limit`)
        return { kind: 'message-too-large', limit: maxMessageCap(maxData, maxMessage) }
      }
      const left = whole - pending.at
      // The frame that ends the message takes all that is left, so it goes out only when the
      // credit covers it. Otherwise a piece goes out of what the credit allows, and the gate
      // waits only at zero credit: the Hub grants credit when it receives a frame and the window
      // is at half or below, so a gate that waits for credit above zero with nothing sent waits
      // for nothing. Without an announced cap nothing is split, and a message the credit does not
      // cover now is refused with `limit`: it could never be sent whole.
      const wholeFrame = left <= maxData
      const covered = outbound.available >= left
      if (!covered && maxMessage === undefined) {
        ctx.log.warn(`websocket stream ${id}: a message of ${left} bytes is over the credit left (${outbound.available}) and the Hub takes no pieces`)
        return { kind: 'message-too-large', limit: maxMessageCap(maxData, maxMessage) }
      }
      const last = covered && wholeFrame
      if (!last && outbound.available === 0) {
        const end = await fromHub()
        if (end) return end
        continue
      }
      const take = last ? left : Math.min(left - 1, maxData, outbound.available)
      outbound.consume(take)
      const piece = pending.payload.subarray(pending.at, pending.at + take)
      pending.at += take
      // A piece that is not the whole message is data-more; the final one is the data frame
      // that gives the message its kind.
      const final = pending.at >= whole
      const sent = final ? ctx.send({ type: 'data', stream: id, text: pending.text, payload: piece }) : ctx.send({ type: 'data-more', stream: id, payload: piece })
      if (!sent) return gone
      if (final) pending = undefined
      continue
    }
    dshNext ??= dsh.next()
    hubNext ??= stream.inbound.next()
    const raced = await Promise.race([dshNext.then((result) => ({ side: 'dsh' as const, result })), hubNext.then((frame) => ({ side: 'hub' as const, frame }))])
    if (raced.side === 'hub') {
      hubNext = undefined
      if (raced.frame === undefined) return gone
      const end = await inboundToDsh(ctx, id, socket, raced.frame, inboundWindow, outbound)
      if (end) return end
      continue
    }
    dshNext = undefined
    if (raced.result.done) return gone
    switch (raced.result.value.kind) {
      case 'message':
        pending = { payload: raced.result.value.payload, text: raced.result.value.text, at: 0 }
        break
      case 'closed': {
        const value = raced.result.value
        return { kind: 'dsh-closed', reason: `DSH closed the WebSocket: ${value.reason} (${value.code})` }
      }
      case 'failed':
        return { kind: 'dsh-failed', reason: raced.result.value.message }
      case 'local':
        return gone
    }
  }
}

/** The most bytes one WebSocket message may take on this tunnel: what the Hub announced, else
 * what one data frame can carry (a Hub that predates the pieces could not join them). */
function maxMessageCap(maxData: number, maxMessage: number | undefined): number {
  return maxMessage === undefined ? maxData : maxMessage
}

/** One frame of the browser side on its way to DSH, with the window granted back as bytes are
 * forwarded; the outcome when the frame ends the stream. The Hub never sends data-more; a
 * receiver treats one as data (the contract, 2026-12-07). */
function inboundToDsh(ctx: StreamCtx, id: number, socket: DshWebSocket, frame: Frame, inboundWindow: Credit, outbound: Credit): Outcome | undefined {
  switch (frame.type) {
    case 'data':
    case 'data-more': {
      // data-more has no text bit: it is a piece of a binary message as far as this side is
      // concerned (the Hub never sends it).
      const text = frame.type === 'data' && frame.text
      if (text) {
        try {
          utf8.decode(frame.payload)
        } catch {
          return { kind: 'bad-text' }
        }
      }
      socket.send(frame.payload, text)
      inboundWindow.consume(frame.payload.byteLength)
      const grant = inboundWindow.takeGrant()
      if (grant !== undefined) ctx.send({ type: 'credit', stream: id, bytes: grant })
      return undefined
    }
    // A WebSocket has no half-close: the browser finished, so DSH's side closes.
    case 'end':
      return { kind: 'browser-finished' }
    case 'close':
      ctx.log.info(`stream ${id} closed by the Hub: ${ctx.closeText(frame.reason)}`)
      return { kind: 'hub-closed' }
    case 'credit':
      if (outbound.grant(frame.bytes) !== undefined) ctx.log.warn(`stream ${id}: a credit frame overflowed the window; ignored`)
      return undefined
    default:
      ctx.log.warn(`stream ${id}: the Hub sent a ${frame.type} on a WebSocket stream; ignored`)
      return undefined
  }
}
