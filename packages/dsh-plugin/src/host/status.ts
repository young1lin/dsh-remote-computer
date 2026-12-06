import type { StatusDocument } from '../shared/status.js'

/**
 * The one status document the page polls: the gate's state plus the facts that explain it.
 * set() merges a patch (an undefined field is removed), snapshot() is what GET answers.
 */
export class StatusModel {
  private doc: StatusDocument

  constructor(initial: StatusDocument) {
    this.doc = { ...initial }
  }

  set(patch: Partial<StatusDocument>): void {
    const next: StatusDocument = { ...this.doc }
    for (const [key, value] of Object.entries(patch) as Array<[keyof StatusDocument, unknown]>) {
      if (value === undefined) delete next[key]
      else (next as unknown as Record<string, unknown>)[key] = value
    }
    this.doc = next
  }

  snapshot(): StatusDocument {
    return { ...this.doc }
  }
}
