// The live activity merge (design docs/designs/hub-event-bus-2026-12-07.md sections 4.4 and 7,
// T11): the bus activity envelope as a list record, and the dedupe-by-id merge of live records
// onto the paged own_activity snapshot. Pure logic; src/activity-merge.test.ts holds it.

import type { ActivityRecord } from './activity.ts';
import type { BusEnvelope } from './bus-frame.ts';

/** The bus envelope as a list record. The own-scoped feed leaves the account ids and names out
 *  (the actor or the subject is always the recipient, audit.rs activity_envelope); they read as
 *  null and describe() puts them into words as "an account". The IP mask is the Hub's own. */
export function recordFromEnvelope(event: Extract<BusEnvelope, { t: 'activity.record' }>): ActivityRecord {
  return {
    id: event.id,
    atMs: event.atMs,
    kind: event.kind,
    actorKind: event.actorKind,
    actorAccountId: null,
    actorName: null,
    subjectAccountId: null,
    subjectName: null,
    machineId: event.machineId ?? null,
    machineLabel: event.machineLabel ?? null,
    ip: event.ip ?? null,
    detail: event.detail ?? {},
  };
}

/** Merge live records onto the shown list, deduped by id: a record already shown keeps its place
 *  and its fields (the REST snapshot carries the names the envelope leaves out); a new one joins
 *  the list, newest first (the id order the Hub pages by). */
export function mergeLive(shown: readonly ActivityRecord[], incoming: readonly ActivityRecord[]): ActivityRecord[] {
  const byId = new Map<number, ActivityRecord>();
  for (const record of shown) byId.set(record.id, record);
  for (const record of incoming) {
    if (!byId.has(record.id)) byId.set(record.id, record);
  }
  return [...byId.values()].sort((a, b) => b.id - a.id);
}
