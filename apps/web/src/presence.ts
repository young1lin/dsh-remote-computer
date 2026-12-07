// The presence reducer (design docs/designs/hub-event-bus-2026-12-07.md sections 4.3 and 7, T10):
// the machines list as the bus presence topic drives it - the snapshot replaces wholesale, the
// deltas merge by machine id (latest wins, an out-of-order time is dropped), and an invalidate or
// a resync asks for a REST re-pull. Pure logic: src/presence.test.ts holds it; the pages
// (TunnelMachines, AddMachine) dispatch into it and render the rows.

import type { MachineSummary } from './api.ts';
import type { BusEnvelope, MachineRow } from './bus-frame.ts';

/** The enter URL of a machine, synthesized exactly like the Hub (crates/hub/src/tunnel/enter.rs
 *  enter_url + encode_path_segment): the id as one path segment, unreserved bytes as they are. */
export function enterUrl(machineId: string): string {
  let segment = '';
  for (const byte of new TextEncoder().encode(machineId)) {
    const char = String.fromCharCode(byte);
    if (/[A-Za-z0-9-._~]/.test(char)) segment += char;
    else segment += '%' + byte.toString(16).toUpperCase().padStart(2, '0');
  }
  return '/api/v0/machines/' + segment + '/enter';
}

/** One snapshot row (relay.rs MachineView) as the list's row: null enter/joinId become undefined. */
export function rowToSummary(row: MachineRow): MachineSummary {
  return {
    id: row.id,
    name: row.name,
    online: row.online,
    enter: row.enter ?? undefined,
    pending: row.pending,
    matchCode: row.matchCode,
    joinId: row.joinId ?? undefined,
    expiresAtMs: row.expiresAtMs,
    expired: row.expired,
  };
}

/** The pending row a machine.joined delta names (the Add page matches it by the ticket's joinId). */
export function summaryFromJoined(event: Extract<BusEnvelope, { t: 'machine.joined' }>): MachineSummary {
  return {
    id: event.machineId,
    name: event.name ?? event.machineId,
    online: false,
    pending: true,
    joinId: event.joinId,
    matchCode: event.matchCode ?? null,
    expiresAtMs: null,
    expired: false,
  };
}

export interface PresenceState {
  rows: MachineSummary[];
  /** A REST answer or a snapshot end has landed (the empty list is a state, not a loading). */
  loaded: boolean;
  /** A snapshot is being collected; its rows replace the list at its end. */
  collecting: boolean;
  pending: MachineSummary[];
  /** Bumped by presence.invalidate and by a bus resync: the page re-pulls GET /api/v0/machines. */
  stale: number;
  /** The last delta time applied per machine id (lowercased): an older one is dropped. */
  lastAt: Record<string, number>;
}

export const initialPresence: PresenceState = { rows: [], loaded: false, collecting: false, pending: [], stale: 0, lastAt: {} };

export type PresenceInput =
  | { type: 'rest'; rows: MachineSummary[] }
  | { type: 'snapshot-begin' }
  | { type: 'snapshot-end' }
  | { type: 'resync' }
  | { type: 'delivery'; event: BusEnvelope };

function sameMachine(a: MachineSummary, id: string): boolean {
  return a.id.toLowerCase() === id.toLowerCase();
}

function upsert(rows: MachineSummary[], row: MachineSummary): MachineSummary[] {
  const at = rows.findIndex((existing) => sameMachine(existing, row.id));
  if (at < 0) return [...rows, row];
  const next = rows.slice();
  next[at] = row;
  return next;
}

export function presenceReducer(state: PresenceState, input: PresenceInput): PresenceState {
  switch (input.type) {
    case 'rest':
      return { ...state, rows: input.rows, loaded: true, collecting: false, pending: [], lastAt: {} };
    case 'snapshot-begin':
      return { ...state, collecting: true, pending: [] };
    case 'snapshot-end':
      return { ...state, rows: state.pending, loaded: true, collecting: false, pending: [], lastAt: {} };
    case 'resync':
      return { ...state, stale: state.stale + 1 };
    case 'delivery':
      return applyEvent(state, input.event);
  }
}

function applyEvent(state: PresenceState, event: BusEnvelope): PresenceState {
  if (event.t === 'machine.row') {
    const row = rowToSummary(event.row);
    return state.collecting
      ? { ...state, pending: upsert(state.pending, row) }
      : { ...state, rows: upsert(state.rows, row) };
  }
  if (event.t === 'presence.invalidate') {
    return { ...state, stale: state.stale + 1 };
  }
  if (event.t !== 'machine.online' && event.t !== 'machine.offline' && event.t !== 'machine.joined'
    && event.t !== 'machine.confirmed' && event.t !== 'machine.rejected' && event.t !== 'machine.removed' && event.t !== 'machine.left') {
    return state;
  }
  const id = event.machineId;
  const key = id.toLowerCase();
  const prevAt = state.lastAt[key];
  if (prevAt !== undefined && event.at < prevAt) return state;
  const lastAt = { ...state.lastAt, [key]: event.at };
  const target = state.collecting ? state.pending : state.rows;
  const existing = target.find((row) => sameMachine(row, id));
  let rows = target;
  switch (event.t) {
    case 'machine.online': {
      const row: MachineSummary = existing
        ? { ...existing, online: true, name: event.name ?? existing.name, enter: existing.pending ? existing.enter : existing.enter ?? enterUrl(id) }
        : { id, name: event.name ?? id, online: true, enter: enterUrl(id), pending: false };
      rows = upsert(target, row);
      break;
    }
    case 'machine.offline':
      if (existing) rows = upsert(target, { ...existing, online: false });
      break;
    case 'machine.joined':
      rows = upsert(target, {
        id,
        name: event.name ?? existing?.name ?? id,
        online: existing?.online ?? false,
        pending: true,
        joinId: event.joinId,
        matchCode: event.matchCode ?? null,
        enter: undefined,
        expiresAtMs: existing?.expiresAtMs ?? null,
        expired: false,
      });
      break;
    case 'machine.confirmed':
      if (existing) {
        rows = upsert(target, {
          ...existing,
          pending: false,
          joinId: undefined,
          matchCode: undefined,
          expiresAtMs: event.expiresAtMs ?? null,
          expired: false,
          enter: existing.enter ?? enterUrl(id),
        });
      }
      break;
    case 'machine.rejected':
    case 'machine.removed':
    case 'machine.left':
      rows = target.filter((row) => !sameMachine(row, id));
      break;
  }
  return state.collecting ? { ...state, pending: rows, lastAt } : { ...state, rows, lastAt };
}
