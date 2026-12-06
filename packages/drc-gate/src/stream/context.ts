// What one stream may use: the upstream, the tunnel's limits, the logger, and the tunnel socket.
import type { Upstream } from '../upstream.js'
import type { Limits } from '../codec/limits.js'
import type { Logger } from '../log.js'
import type { Frame } from '../codec/frame.js'
import type { CloseCode, CloseReason } from '../codec/payload.js'

export interface StreamCtx {
  upstream: Upstream
  limits: Limits
  /** The most bytes one WebSocket message may take; undefined when the Hub announced none, which
   * means it predates the data-more pieces and must never receive one (the contract, 2026-12-07). */
  maxMessageBytes?: number
  log: Logger
  /** Send a frame on the tunnel; false once the tunnel is gone. */
  send(frame: Frame): boolean
  /** Tell the Hub the stream is over (close); the stream ends after this. */
  close(id: number, code: CloseCode, message: string): boolean
  /** The Hub's answer to a close frame: a short text for the log. */
  closeText(reason: CloseReason): string
}
