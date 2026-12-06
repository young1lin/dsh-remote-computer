// Per-direction stream credit (protocol/page-tunnel-v0.md, "Streams": each side starts a
// stream with 1 MiB of credit, the receiver grants more once half is consumed, and a sender
// never exceeds the credit it has). The counter is a JS number bounded by MAX_SAFE_INTEGER
// where the Rust codec's is a u64: a grant that would pass that bound is refused, nothing wraps.

export type CreditError =
  | { kind: 'insufficient'; available: number; requested: number }
  | { kind: 'overflow' }

/** Flow-control accounting for one direction of one stream. */
export class Credit {
  private readonly initialBytes: number
  private left: number

  constructor(initial: number) {
    // A u32 on the wire; anything larger is still tracked as a safe integer, never truncated.
    this.initialBytes = Number.isSafeInteger(initial) && initial > 0 ? initial : 0
    this.left = this.initialBytes
  }

  /** The window size the stream started with. */
  get initial(): number {
    return this.initialBytes
  }

  /** The bytes the peer may still send (receiver's view) or this side may still send. */
  get available(): number {
    return this.left
  }

  /** The window is at or below half its initial size: the receiver grants now. */
  get needsMore(): boolean {
    return this.left <= Math.floor(this.initialBytes / 2)
  }

  /** Marks bytes as sent or received; refused (and unchanged) when more than what is available. */
  consume(bytes: number): CreditError | undefined {
    if (bytes > this.left) return { kind: 'insufficient', available: this.left, requested: bytes }
    this.left -= bytes
    return undefined
  }

  /** Adds a grant the peer sent; refused (and unchanged) when the counter would overflow. */
  grant(bytes: number): CreditError | undefined {
    const sum = this.left + bytes
    if (sum > Number.MAX_SAFE_INTEGER) return { kind: 'overflow' }
    this.left = sum
    return undefined
  }

  /** The receiver's move: when needsMore is true, tops the window back up to initial and
   * returns the amount to send as a credit frame; otherwise undefined. */
  takeGrant(): number | undefined {
    if (!this.needsMore) return undefined
    const amount = this.initialBytes - this.left
    if (amount <= 0) return undefined
    this.left = this.initialBytes
    return amount
  }
}

export function creditErrorText(error: CreditError): string {
  return error.kind === 'insufficient' ? `cannot consume ${error.requested} byte(s) of ${error.available} available` : 'the grant would overflow the credit counter'
}
