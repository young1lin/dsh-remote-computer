// A queue awaited one item at a time: the inbound frames of one stream, the messages of one
// WebSocket. Closing it ends every waiter with undefined.
export class AsyncQueue<T> {
  private readonly items: T[] = []
  private readonly waiters: ((item: IteratorResult<T>) => void)[] = []
  private closed = false

  push(item: T): void {
    const waiter = this.waiters.shift()
    if (waiter) waiter({ value: item, done: false })
    else this.items.push(item)
  }

  close(): void {
    this.closed = true
    for (const waiter of this.waiters.splice(0)) waiter({ value: undefined as never, done: true })
  }

  get isClosed(): boolean {
    return this.closed
  }

  /** The next item, or undefined once the queue is closed and drained. */
  next(): Promise<T | undefined> {
    if (this.items.length > 0) return Promise.resolve(this.items.shift())
    if (this.closed) return Promise.resolve(undefined)
    return new Promise((resolve) => this.waiters.push((result) => resolve(result.done ? undefined : result.value)))
  }

  /** Drop what is queued and end the waiters. */
  clear(): void {
    this.items.length = 0
    this.close()
  }
}
