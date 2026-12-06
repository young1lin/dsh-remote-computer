// The life of one ProveDialog (a finding of the independent review of 2026-12-05): a proof on its way holds the
// dialog open, so Escape and a click on the mask do nothing until the Hub answers, and an answer that arrives
// after the dialog is gone (its page unmounted it) acts on nothing. Without this, a code sent and then an Escape
// closed the dialog, and the proof's success still ran the caller's action (an account deletion, a password
// change) that the person had just cancelled.

export interface ProofGuard {
  /** The dialog is shown (again: a development double mount closes and reopens it). */
  opened(): void;
  /** The dialog is gone: a later answer acts on nothing. */
  closed(): void;
  /** Start a proof: false while one is already on its way or the dialog is gone. */
  begin(): boolean;
  /** The proof was refused or failed: the dialog may close again. */
  fail(): void;
  /** The proof succeeded: true when the dialog is still there for the caller to act on it. */
  settle(): boolean;
  /** Whether Escape or the mask may close the dialog now: never while a proof is on its way. */
  mayClose(): boolean;
}

export function proofGuard(): ProofGuard {
  let pending = false;
  let open = true;
  return {
    opened() {
      open = true;
    },
    closed() {
      open = false;
    },
    begin() {
      if (pending || !open) return false;
      pending = true;
      return true;
    },
    fail() {
      pending = false;
    },
    settle() {
      pending = false;
      return open;
    },
    mayClose() {
      return !pending;
    },
  };
}
