// The Hub event bus client (design docs/designs/hub-event-bus-2026-12-07.md sections 4.5 and 7,
// T8): one lazily-connected WebSocket per page load, shared by every page's subscriptions. Pages
// subscribe (topic, machine) keys and render the deliveries; this manager owns the socket, the
// grace-close after the last unsubscribe (~5 s), the visibility pause (hidden = zero bytes), the
// bfcache/pageshow reopen, the capped backoff with jitter, and the terminal 401/403 refusal.
//
// The browser WebSocket API does not expose the upgrade's HTTP status, so an auth refusal is
// detected by re-authorizing through REST (api.whoami, the same locked_session gate) before each
// reconnect and on every resync: a 401/403 there is terminal - the client stops and the app
// returns to login. Every seam (transport, visibility, timers, authorize, randomness) is
// injectable, so src/bus.test.ts runs the whole manager under node --test with a fake socket.

import { ApiError } from './api-error.ts';
import { api } from './api.ts';
import {
  decodeSamples, parseEnvelope, subscribeOp, unsubscribeOp, topicOfEnvelope,
  type BusEnvelope, type BusTopic, type TrafficSample,
} from './bus-frame.ts';
import { GRACE_MS, backoffDelay, transition, type BusSignal, type BusState } from './bus-reconnect.ts';

export type { BusState } from './bus-reconnect.ts';
export type { BusTopic, TrafficSample } from './bus-frame.ts';

/** What a subscriber receives: the subscribe ack (with the traffic slots), the snapshot markers,
 *  the text events, the decoded binary samples, a resync signal, or a refusal with its code. */
export type BusDelivery =
  | { kind: 'subscribed'; topics: BusTopic[]; slots: Record<string, number> }
  | { kind: 'snapshot-begin'; topic: BusTopic }
  | { kind: 'snapshot-end'; topic: BusTopic }
  | { kind: 'event'; event: BusEnvelope }
  | { kind: 'samples'; samples: TrafficSample[] }
  | { kind: 'resync'; topics: BusTopic[] }
  | { kind: 'error'; code: string; message: string };

export type BusListener = (delivery: BusDelivery) => void;

/** The socket surface the manager needs (a real WebSocket adapted, or a fake in the tests). */
export interface BusSocket {
  send(data: string): void;
  close(): void;
  onopen: (() => void) | null;
  onclose: (() => void) | null;
  onerror: (() => void) | null;
  onmessage: ((data: string | Uint8Array) => void) | null;
}

/** The injectable seams: transport, visibility, pageshow, timers, re-auth and jitter randomness. */
export interface BusSeams {
  connect(): BusSocket;
  hidden(): boolean;
  onVisibility(cb: (hidden: boolean) => void): () => void;
  onPageShow(cb: () => void): () => void;
  timer(cb: () => void, ms: number): unknown;
  cancelTimer(handle: unknown): void;
  /** Re-authorize the session (REST whoami); throws ApiError 401/403 when the session is gone. */
  authorize(): Promise<void>;
  random(): number;
}

interface Key {
  topic: BusTopic;
  /** 'all', or one machine id lowercased (the server lowercases its filter too). */
  machine: string;
  listeners: Set<BusListener>;
  acked: boolean;
  pendingId: string | null;
  lastSeq: number;
}

function keyOf(topic: BusTopic, machine: string): string {
  return topic + '|' + machine;
}

export class BusClient {
  private seams: BusSeams;
  private state: BusState = 'idle';
  private socket: BusSocket | null = null;
  private keys = new Map<string, Key>();
  private stateListeners = new Set<(state: BusState) => void>();
  private attempt = 0;
  private idCounter = 0;
  private graceHandle: unknown = null;
  private retryHandle: unknown = null;
  /** True while WE close the socket (grace, hide, reset): its onclose must not reconnect. */
  private intentional = false;
  private offVisibility: () => void;
  private offPageShow: () => void;

  constructor(seams: BusSeams) {
    this.seams = seams;
    this.offVisibility = seams.onVisibility((hidden) => {
      if (hidden) this.pause();
      else this.wake();
    });
    // A bfcache restore froze the old socket: reopen and resync even if the state still says live.
    this.offPageShow = seams.onPageShow(() => this.reopen());
  }

  getState(): BusState {
    return this.state;
  }

  onState(cb: (state: BusState) => void): () => void {
    this.stateListeners.add(cb);
    return () => {
      this.stateListeners.delete(cb);
    };
  }

  /** Subscribe one (topic, machine) key per topic; the returned function unsubscribes them all.
   *  The first subscriber connects the socket; the last one gone starts the grace-close. */
  subscribe(topics: BusTopic[], machine: string | 'all', onEvent: BusListener): () => void {
    const norm = machine && machine !== 'all' ? machine.toLowerCase() : 'all';
    const added: Key[] = [];
    for (const topic of topics) {
      const id = keyOf(topic, norm);
      let key = this.keys.get(id);
      if (!key) {
        key = { topic, machine: norm, listeners: new Set(), acked: false, pendingId: null, lastSeq: 0 };
        this.keys.set(id, key);
      }
      key.listeners.add(onEvent);
      added.push(key);
      this.cancelGrace();
      if (this.state === 'live') this.sendSubscribe(key);
    }
    // A hidden tab never opens a socket (D7: hidden = zero bytes); wake() connects on visible.
    if (this.state === 'idle' && !this.seams.hidden()) this.start('subscribe');
    return () => {
      for (const key of added) this.removeListener(key, onEvent);
    };
  }

  /** Close everything and forget the terminal refusal (a new sign-in on the same page load). */
  reset(): void {
    this.cancelGrace();
    this.cancelRetry();
    this.closeSocket();
    this.keys.clear();
    this.attempt = 0;
    this.setState(transition(this.state, 'reset'));
  }

  /** Release the seams' listeners (the tests; a page load keeps the singleton until it ends). */
  dispose(): void {
    this.reset();
    this.offVisibility();
    this.offPageShow();
  }

  private setState(next: BusState): void {
    if (next === this.state) return;
    this.state = next;
    for (const cb of [...this.stateListeners]) cb(next);
  }

  private start(signal: BusSignal): void {
    const next = transition(this.state, signal);
    this.setState(next);
    if (next === 'connecting' && this.socket === null) this.createSocket();
  }

  private createSocket(): void {
    this.intentional = false;
    const socket = this.seams.connect();
    this.socket = socket;
    socket.onopen = () => {
      if (this.socket !== socket) return;
      this.attempt = 0;
      this.setState(transition(this.state, 'open'));
      for (const key of this.keys.values()) {
        key.acked = false;
        key.pendingId = null;
        key.lastSeq = 0;
        this.sendSubscribe(key);
      }
    };
    socket.onclose = () => {
      if (this.socket !== socket) return;
      this.socket = null;
      this.dropped();
    };
    socket.onerror = () => {
      if (this.socket !== socket) return;
      this.dropped();
    };
    socket.onmessage = (data) => {
      if (this.socket !== socket) return;
      if (typeof data === 'string') this.handleText(data);
      else this.handleBinary(data);
    };
  }

  private closeSocket(): void {
    if (this.socket === null) return;
    this.intentional = true;
    const socket = this.socket;
    this.socket = null;
    socket.close();
  }

  /** An unexpected close (or error): reconnect with backoff while subscribers remain. */
  private dropped(): void {
    if (this.intentional) return;
    if (this.state !== 'connecting' && this.state !== 'live') return;
    const next = transition(this.state, 'close');
    this.setState(next);
    if (next === 'reconnecting') this.scheduleRetry();
  }

  private scheduleRetry(): void {
    this.cancelRetry();
    const delay = backoffDelay(this.attempt, this.seams.random);
    this.attempt += 1;
    this.retryHandle = this.seams.timer(() => {
      this.retryHandle = null;
      if (this.state !== 'reconnecting') return;
      if (this.keys.size === 0) {
        this.setState(transition(this.state, 'grace'));
        return;
      }
      // Re-authorize first: the browser cannot read the upgrade's HTTP status, so a 401/403
      // here is the terminal refusal (the session ended while the socket was down).
      this.seams.authorize().then(
        () => {
          if (this.state === 'reconnecting' && !this.seams.hidden()) this.start('retry');
        },
        (error: unknown) => {
          if (error instanceof ApiError && (error.status === 401 || error.status === 403)) this.terminal();
          else if (this.state === 'reconnecting') this.scheduleRetry();
        },
      );
    }, delay);
  }

  private terminal(): void {
    this.cancelGrace();
    this.cancelRetry();
    this.closeSocket();
    this.setState(transition(this.state, 'auth-refused'));
  }

  private pause(): void {
    this.cancelGrace();
    this.cancelRetry();
    this.closeSocket();
    this.setState(transition(this.state, 'hide'));
  }

  /** Visible again (or a bfcache restore): reopen with a fresh snapshot while subscribers remain. */
  private wake(): void {
    if (this.state === 'paused' || this.state === 'idle') {
      if (this.keys.size === 0) {
        this.setState(transition(this.state, 'grace'));
        return;
      }
      if (this.seams.hidden()) return;
      this.attempt = 0;
      this.start(this.state === 'paused' ? 'show' : 'subscribe');
    }
  }

  private reopen(): void {
    this.cancelGrace();
    this.cancelRetry();
    this.closeSocket();
    this.setState(transition(this.state, 'hide'));
    this.wake();
  }

  private cancelGrace(): void {
    if (this.graceHandle !== null) {
      this.seams.cancelTimer(this.graceHandle);
      this.graceHandle = null;
    }
  }

  private cancelRetry(): void {
    if (this.retryHandle !== null) {
      this.seams.cancelTimer(this.retryHandle);
      this.retryHandle = null;
    }
  }

  private removeListener(key: Key, listener: BusListener): void {
    const id = keyOf(key.topic, key.machine);
    const current = this.keys.get(id);
    if (current !== key) return;
    key.listeners.delete(listener);
    if (key.listeners.size > 0) return;
    this.keys.delete(id);
    // Unsubscribe a key the server may already hold: acked, or still awaiting its ack (a quick
    // subscribe/unsubscribe, e.g. a dev double-mount, must not orphan the server subscription).
    if (this.state === 'live' && this.socket !== null && (key.acked || key.pendingId !== null)) {
      this.idCounter += 1;
      this.socket.send(unsubscribeOp('u' + this.idCounter, [key.topic], key.machine));
    }
    if (this.keys.size === 0 && (this.state === 'live' || this.state === 'connecting' || this.state === 'reconnecting')) {
      this.cancelRetry();
      this.graceHandle = this.seams.timer(() => {
        this.graceHandle = null;
        if (this.keys.size === 0) {
          this.closeSocket();
          this.setState(transition(this.state, 'grace'));
        }
      }, GRACE_MS);
    }
  }

  private sendSubscribe(key: Key): void {
    if (this.socket === null || this.state !== 'live' || key.pendingId !== null) return;
    this.idCounter += 1;
    const id = 's' + this.idCounter;
    key.pendingId = id;
    key.acked = false;
    this.socket.send(subscribeOp(id, [key.topic], key.machine));
  }

  private deliver(key: Key, delivery: BusDelivery): void {
    for (const listener of [...key.listeners]) listener(delivery);
  }

  private handleBinary(data: Uint8Array): void {
    const samples = decodeSamples(data);
    if (samples.length === 0) return;
    for (const key of this.keys.values()) {
      if (key.topic === 'traffic') this.deliver(key, { kind: 'samples', samples });
    }
  }

  private handleText(text: string): void {
    const envelope = parseEnvelope(text);
    if (envelope === null) return;
    switch (envelope.t) {
      case 'subscribed': {
        for (const key of this.keys.values()) {
          if (key.pendingId !== null && key.pendingId === envelope.id) {
            key.pendingId = null;
            key.acked = true;
            this.deliver(key, { kind: 'subscribed', topics: envelope.topics, slots: envelope.slots });
          }
        }
        return;
      }
      case 'unsubscribed':
      case 'pong':
        return;
      case 'snapshot.begin':
      case 'snapshot.end': {
        const topic = envelope.topic;
        for (const key of this.keys.values()) {
          if (key.topic === topic) this.deliver(key, { kind: envelope.t === 'snapshot.begin' ? 'snapshot-begin' : 'snapshot-end', topic });
        }
        return;
      }
      case 'error': {
        let matched = false;
        for (const key of this.keys.values()) {
          if (envelope.id != null && key.pendingId === envelope.id) {
            key.pendingId = null;
            this.deliver(key, { kind: 'error', code: envelope.code, message: envelope.message });
            matched = true;
          }
        }
        if (!matched) {
          for (const key of this.keys.values()) this.deliver(key, { kind: 'error', code: envelope.code, message: envelope.message });
        }
        return;
      }
      case 'resync':
        this.handleResync(envelope.topics);
        return;
      default:
        this.handleEvent(envelope);
    }
  }

  private handleEvent(envelope: BusEnvelope): void {
    const topic = topicOfEnvelope(envelope.t);
    if (topic === null) return;
    const machine = 'machineId' in envelope && typeof envelope.machineId === 'string' ? envelope.machineId.toLowerCase() : null;
    const rowId = envelope.t === 'machine.row' ? envelope.row.id.toLowerCase() : null;
    const filter = machine ?? rowId;
    const seq = 'seq' in envelope && typeof envelope.seq === 'number' ? envelope.seq : null;
    let gap = false;
    for (const key of this.keys.values()) {
      if (key.topic !== topic) continue;
      if (key.machine !== 'all' && filter !== key.machine) continue;
      if (seq !== null) {
        if (key.lastSeq > 0 && seq > key.lastSeq + 1) gap = true;
        if (seq > key.lastSeq) key.lastSeq = seq;
      }
      this.deliver(key, { kind: 'event', event: envelope });
    }
    // A sequence gap is a drop the server did not signal: resync the topic ourselves.
    if (gap) this.handleResync([topic]);
  }

  private handleResync(topics: BusTopic[]): void {
    const affected = [...this.keys.values()].filter((key) => topics.includes(key.topic));
    for (const key of affected) this.deliver(key, { kind: 'resync', topics });
    // A fresh subscribe replaces the key and re-reads the snapshot (the traffic ring included).
    if (this.state === 'live') {
      for (const key of affected) {
        key.pendingId = null;
        this.sendSubscribe(key);
      }
    }
    // The session may have ended: re-authorize, and a 401/403 is terminal.
    this.seams.authorize().catch((error: unknown) => {
      if (error instanceof ApiError && (error.status === 401 || error.status === 403)) this.terminal();
    });
  }
}

/** The browser seams: a same-origin WebSocket (the cookie rides the upgrade; nothing in the URL),
 *  document visibility, persisted pageshow, window timers, whoami as the auth probe. */
function browserSeams(): BusSeams {
  return {
    connect() {
      const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      const ws = new WebSocket(protocol + '//' + window.location.host + '/api/v0/bus');
      ws.binaryType = 'arraybuffer';
      const socket: BusSocket = {
        send: (data) => ws.send(data),
        close: () => ws.close(),
        onopen: null,
        onclose: null,
        onerror: null,
        onmessage: null,
      };
      ws.onopen = () => socket.onopen?.();
      ws.onclose = () => socket.onclose?.();
      ws.onerror = () => socket.onerror?.();
      ws.onmessage = (event) => {
        socket.onmessage?.(typeof event.data === 'string' ? event.data : new Uint8Array(event.data as ArrayBuffer));
      };
      return socket;
    },
    hidden: () => document.visibilityState === 'hidden',
    onVisibility(cb) {
      const handler = () => cb(document.visibilityState === 'hidden');
      document.addEventListener('visibilitychange', handler);
      return () => document.removeEventListener('visibilitychange', handler);
    },
    onPageShow(cb) {
      const handler = (event: PageTransitionEvent) => {
        if (event.persisted) cb();
      };
      window.addEventListener('pageshow', handler);
      return () => window.removeEventListener('pageshow', handler);
    },
    timer: (cb, ms) => window.setTimeout(cb, ms),
    cancelTimer: (handle) => window.clearTimeout(handle as number),
    authorize: async () => {
      await api.whoami();
    },
    random: () => Math.random(),
  };
}

let singleton: BusClient | null = null;

/** The per-page-load singleton (the app has no router: every navigation is a new page load, a new
 *  sign-in check and a new snapshot). Created on first use; no socket until the first subscribe. */
export function getBus(): BusClient {
  if (singleton === null) singleton = new BusClient(browserSeams());
  return singleton;
}
