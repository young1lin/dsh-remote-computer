/**
 * The status document the page last read from the Host half, kept for the next opening of the
 * Remote Computer page. Without it an opening painted a loading card and the join form, then,
 * one request later, the joined page: two frames of the wrong page and a jump in height. The
 * plugin reads the status once when the page loads (seedStatus), and the panel keeps the copy
 * current with what it shows (rememberStatus); an opening paints that copy at once and reads the
 * Host again straight away, as its poll always did.
 */
import { waitingForConfirmation, type StatusDocument } from '../shared/status'
import { fetchStatus } from './api'

/** Poll cadence: every 3 s while not joined or waiting for the Hub to confirm the code, every 15 s once paired. */
export const POLL_MS = { joining: 3000, confirming: 3000, joined: 15000 } as const

/** How long the page waits before reading the status again after reading this document. */
export function pollDelay(status: StatusDocument | undefined): number {
  if (status !== undefined && waitingForConfirmation(status)) return POLL_MS.confirming
  return status?.state === 'joined' ? POLL_MS.joined : POLL_MS.joining
}

let known: StatusDocument | undefined

/** The status document the page read last, if any. */
export function knownStatus(): StatusDocument | undefined {
  return known
}

/** Keep the document the page now shows for the next opening. */
export function rememberStatus(status: StatusDocument): void {
  known = status
}

/**
 * Read the status once while the page loads, so the first opening already has it. A failed read
 * leaves nothing behind: the panel then reads and reports the error itself. The returned
 * disposer, run when the plugin's browser half unloads, drops the copy and ignores a read still
 * under way.
 */
export function seedStatus(read: () => Promise<StatusDocument> = () => fetchStatus()): () => void {
  let live = true
  read().then(
    (status) => {
      if (live && known === undefined) known = status
    },
    () => {},
  )
  return () => {
    live = false
    known = undefined
  }
}
