// The wire frames of the Hub event bus (crates/hub/src/bus.rs and bus_ws.rs, design
// docs/designs/hub-event-bus-2026-12-07.md section 4): the binary traffic sample codec, the text
// envelope parser and the uplink builders. Pure logic: no DOM, no socket, no timer - the manager
// (src/bus.ts) wires it to a transport, and src/bus-frame.test.ts holds it to the Rust vectors.

/** The three topics of the bus. */
export type BusTopic = 'presence' | 'traffic' | 'activity';

export const BUS_TOPICS: readonly BusTopic[] = ['presence', 'traffic', 'activity'];

export function isTopic(value: unknown): value is BusTopic {
  return value === 'presence' || value === 'traffic' || value === 'activity';
}

/** One decoded binary traffic sample. Rates are bytes per second (u32 saturating on the wire);
 *  kind 0 is the account aggregate (slot 0), kind 1 a per-machine sample (its assigned slot).
 *  The tunnel rates always ride in the frame, so the ECG overlay toggle is client-side. */
export interface TrafficSample {
  kind: number;
  slot: number;
  /** Epoch milliseconds (u64 on the wire). */
  ts: number;
  wireIn: number;
  wireOut: number;
  tunnelIn: number;
  tunnelOut: number;
}

/** The fixed binary layout: [u8 kind][u8 slot][u64 ts_ms][u32 wire_in][u32 wire_out][u32 tunnel_in][u32 tunnel_out], little-endian. */
export const SAMPLE_BYTES = 26;

/** Decode a binary frame: one sample, or a snapshot chunk of concatenated fixed-width records.
 *  A trailing partial record (never sent by the Hub) is ignored; an empty frame decodes to nothing. */
export function decodeSamples(data: Uint8Array): TrafficSample[] {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const count = Math.floor(data.byteLength / SAMPLE_BYTES);
  const samples: TrafficSample[] = [];
  for (let i = 0; i < count; i += 1) {
    const at = i * SAMPLE_BYTES;
    samples.push({
      kind: view.getUint8(at),
      slot: view.getUint8(at + 1),
      ts: Number(view.getBigUint64(at + 2, true)),
      wireIn: view.getUint32(at + 10, true),
      wireOut: view.getUint32(at + 14, true),
      tunnelIn: view.getUint32(at + 18, true),
      tunnelOut: view.getUint32(at + 22, true),
    });
  }
  return samples;
}

/** Encode one sample in the same layout (the test fixtures and the round-trip proof). The ts
 *  may be a bigint: the wire is u64, and a test vector can exceed the safe integer range. */
export function encodeSample(kind: number, slot: number, ts: number | bigint, rates: readonly [number, number, number, number]): Uint8Array {
  const out = new Uint8Array(SAMPLE_BYTES);
  const view = new DataView(out.buffer);
  view.setUint8(0, kind);
  view.setUint8(1, slot);
  view.setBigUint64(2, BigInt(ts), true);
  view.setUint32(10, rates[0], true);
  view.setUint32(14, rates[1], true);
  view.setUint32(18, rates[2], true);
  view.setUint32(22, rates[3], true);
  return out;
}

/** One machines-list row as the presence snapshot carries it (relay.rs MachineView, camelCase). */
export interface MachineRow {
  id: string;
  name: string;
  online: boolean;
  capabilities?: unknown;
  lastSeenAtMs?: number | null;
  enter: string | null;
  pending: boolean;
  matchCode: string | null;
  joinId: string | null;
  joinExpired?: boolean;
  expiresAtMs: number | null;
  expired: boolean;
}

/** The text envelopes the Hub sends (bus_ws.rs): control frames, the presence snapshot row, the
 *  presence deltas and the activity record. A delivered delta carries the per-topic seq. */
export type BusEnvelope =
  | { t: 'subscribed'; id: string | null; topics: BusTopic[]; slots: Record<string, number> }
  | { t: 'unsubscribed'; id: string | null; topics: BusTopic[] }
  | { t: 'snapshot.begin'; topic: BusTopic }
  | { t: 'snapshot.end'; topic: BusTopic }
  | { t: 'error'; id?: string | null; code: string; message: string }
  | { t: 'resync'; topics: BusTopic[] }
  | { t: 'pong' }
  | { t: 'machine.row'; row: MachineRow }
  | { t: 'machine.online'; machineId: string; name?: string; at: number; seq?: number }
  | { t: 'machine.offline'; machineId: string; at: number; seq?: number }
  | { t: 'machine.joined'; machineId: string; name?: string | null; joinId: string; matchCode?: string | null; at: number; seq?: number }
  | { t: 'machine.confirmed'; machineId: string; expiresAtMs?: number | null; at: number; seq?: number }
  | { t: 'machine.rejected'; machineId: string; at: number; seq?: number }
  | { t: 'machine.removed'; machineId: string; at: number; seq?: number }
  | { t: 'machine.left'; machineId: string; at: number; seq?: number }
  | { t: 'presence.invalidate'; machineId: string; at: number; seq?: number }
  | { t: 'activity.record'; id: number; kind: string; atMs: number; actorKind: string; detail?: Record<string, unknown>; machineId?: string; machineLabel?: string; ip?: string; seq?: number };

/** The topic an envelope's t names (bus.rs Topic::of_envelope); null for control and unknown frames. */
export function topicOfEnvelope(t: string): BusTopic | null {
  if (t === 'activity.record') return 'activity';
  if (t === 'machine.row' || t === 'presence.invalidate' || t.startsWith('machine.')) return 'presence';
  return null;
}

const KNOWN = new Set<string>([
  'subscribed', 'unsubscribed', 'snapshot.begin', 'snapshot.end', 'error', 'resync', 'pong',
  'machine.row', 'machine.online', 'machine.offline', 'machine.joined', 'machine.confirmed',
  'machine.rejected', 'machine.removed', 'machine.left', 'presence.invalidate', 'activity.record',
]);

function topicList(value: unknown): BusTopic[] | null {
  if (!Array.isArray(value)) return null;
  const topics: BusTopic[] = [];
  for (const item of value) {
    if (!isTopic(item)) return null;
    topics.push(item);
  }
  return topics;
}

/** Parse one text frame into its envelope, or null when it is not a known, well-formed one.
 *  Remote content is untrusted data: nothing here throws, and an unknown frame is dropped. */
export function parseEnvelope(text: string): BusEnvelope | null {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return null;
  const obj = value as Record<string, unknown>;
  const t = obj.t;
  if (typeof t !== 'string' || !KNOWN.has(t)) return null;
  switch (t) {
    case 'subscribed':
    case 'unsubscribed': {
      const topics = topicList(obj.topics);
      if (topics === null) return null;
      const slots: Record<string, number> = {};
      if (t === 'subscribed' && typeof obj.slots === 'object' && obj.slots !== null) {
        for (const [machine, slot] of Object.entries(obj.slots as Record<string, unknown>)) {
          if (typeof slot === 'number') slots[machine] = slot;
        }
      }
      return t === 'subscribed'
        ? { t, id: typeof obj.id === 'string' ? obj.id : null, topics, slots }
        : { t, id: typeof obj.id === 'string' ? obj.id : null, topics };
    }
    case 'snapshot.begin':
    case 'snapshot.end':
      return isTopic(obj.topic) ? { t, topic: obj.topic } : null;
    case 'error':
      return typeof obj.code === 'string' && typeof obj.message === 'string'
        ? { t, id: typeof obj.id === 'string' ? obj.id : null, code: obj.code, message: obj.message }
        : null;
    case 'resync': {
      const topics = topicList(obj.topics);
      return topics === null ? null : { t, topics };
    }
    case 'pong':
      return { t };
    case 'machine.row': {
      const row = obj.row;
      if (typeof row !== 'object' || row === null) return null;
      const r = row as Record<string, unknown>;
      if (typeof r.id !== 'string' || typeof r.name !== 'string' || typeof r.online !== 'boolean') return null;
      return { t, row: r as unknown as MachineRow };
    }
    case 'activity.record':
      if (typeof obj.id !== 'number' || typeof obj.kind !== 'string' || typeof obj.atMs !== 'number' || typeof obj.actorKind !== 'string') return null;
      return obj as unknown as BusEnvelope;
    default: {
      // The presence deltas: a machine id and a time are the least every one carries.
      if (typeof obj.machineId !== 'string' || typeof obj.at !== 'number') return null;
      if (t === 'machine.joined' && typeof obj.joinId !== 'string') return null;
      return obj as unknown as BusEnvelope;
    }
  }
}

/** The subscribe uplink (bus.rs parse_uplink): t, a client-unique id, 1..3 topics, and the machine
 *  filter only when it names one machine ("all" is the default and is left out). No other field:
 *  the account is bound by the session, and the Hub refuses an unknown one. */
export function subscribeOp(id: string, topics: BusTopic[], machine?: string): string {
  return JSON.stringify({ t: 'subscribe', id, topics, ...(machine && machine !== 'all' ? { machine } : {}) });
}

/** The unsubscribe uplink of the same key. */
export function unsubscribeOp(id: string, topics: BusTopic[], machine?: string): string {
  return JSON.stringify({ t: 'unsubscribe', id, topics, ...(machine && machine !== 'all' ? { machine } : {}) });
}

/** The ping uplink; the Hub answers {t:"pong"}. */
export const PING_OP = '{"t":"ping"}';
