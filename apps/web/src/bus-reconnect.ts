// The reconnect state machine of the bus client (design section 4.5): the states a connection
// moves through, the capped backoff with jitter, and the pure transitions between them. The
// manager (src/bus.ts) owns the sockets and timers; this module decides, and the tests hold it.

/** idle: no subscriber, no socket. connecting: a socket is opening. live: open and subscribed.
 *  reconnecting: waiting out a backoff after an unexpected close. paused: the tab is hidden, the
 *  socket is closed (zero bytes). closed-auth: a 401/403 refusal - terminal until reset. */
export type BusState = 'idle' | 'connecting' | 'live' | 'reconnecting' | 'paused' | 'closed-auth';

/** What happened: a first subscriber, a socket open, an unexpected close, the tab hiding or
 *  showing, an auth refusal, a backoff timer due, the grace timer due, or an explicit reset. */
export type BusSignal = 'subscribe' | 'open' | 'close' | 'hide' | 'show' | 'auth-refused' | 'retry' | 'grace' | 'reset';

export const BACKOFF_BASE_MS = 1000;
export const BACKOFF_CAP_MS = 30000;
/** The grace after the last unsubscribe before the socket closes (design: ~5s). */
export const GRACE_MS = 5000;

/** The delay before reconnect attempt `attempt` (0-based): exponential from one second, capped
 *  at 30 s, with +/-25% jitter so K clients do not stampede (C10). rand is injectable. */
export function backoffDelay(attempt: number, rand: () => number): number {
  const raw = Math.min(BACKOFF_CAP_MS, BACKOFF_BASE_MS * 2 ** Math.max(0, Math.floor(attempt)));
  return Math.min(BACKOFF_CAP_MS, Math.round(raw * (0.75 + 0.5 * rand())));
}

/** The next state. closed-auth absorbs everything but reset; a hidden tab never connects
 *  (subscribe while paused stays paused); show only wakes a paused client (the manager signals
 *  it with subscribers present, and grace when there are none). */
export function transition(state: BusState, signal: BusSignal): BusState {
  if (signal === 'reset') return 'idle';
  if (state === 'closed-auth') return 'closed-auth';
  if (signal === 'auth-refused') return 'closed-auth';
  switch (signal) {
    case 'subscribe':
      return state === 'idle' ? 'connecting' : state;
    case 'open':
      return state === 'connecting' ? 'live' : state;
    case 'close':
      return state === 'connecting' || state === 'live' ? 'reconnecting' : state;
    case 'hide':
      return state === 'connecting' || state === 'live' || state === 'reconnecting' ? 'paused' : state;
    case 'show':
      return state === 'paused' ? 'connecting' : state;
    case 'retry':
      return state === 'reconnecting' ? 'connecting' : state;
    case 'grace':
      return 'idle';
  }
}
