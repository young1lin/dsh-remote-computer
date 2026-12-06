// The matching code of a join (contract: "Confirmation by matching code"; Q5 of the 2026-12-04 flow
// review): the six digits the plugin shows and the Hub's machine list shows once this machine took
// the ticket, which the person compares before confirming on the Hub. It binds the ticket and the
// device key that took it: the first 3 bytes of SHA-256("drc-match-code/1" || SHA-256(ticket) ||
// public key) as a big-endian integer, modulo 1e6, zero-padded. A device that took a leaked link
// shows another code. The same computation as the Hub's and the Rust gate's (page_tunnel::join),
// tested against crates/page-tunnel/vectors/match-code-v0.json.
import { createHash } from 'node:crypto'

/** The domain label hashed before the ticket and the key. */
export const MATCH_CODE_LABEL = 'drc-match-code/1'

/** The six digits of the join of `ticket` by the device with the 32-byte Ed25519 public key `publicKey`. */
export function matchCode(ticket: string, publicKey: Uint8Array): string {
  if (publicKey.byteLength !== 32) throw new TypeError('the device public key is 32 bytes')
  const ticketHash = createHash('sha256').update(ticket, 'utf8').digest()
  const digest = createHash('sha256').update(MATCH_CODE_LABEL, 'utf8').update(ticketHash).update(publicKey).digest()
  return String(digest.readUIntBE(0, 3) % 1_000_000).padStart(6, '0')
}
