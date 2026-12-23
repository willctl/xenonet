// The errors a script can catch by class. Each also survives the journal: a resumed run throws the
// same class again, so a script's `catch` takes the same branch.

export type FailureKind = "signed_out" | "rate_limited" | "timed_out" | "not_installed" | "bad_output" | "crashed";

export class XenoError extends Error {
  /** The call it came from, so a resume knows which one to try again. */
  key?: string;
  constructor(message: string) {
    super(message);
    this.name = new.target.name;
  }
}
/** The grant has no tokens or minutes left for this call. */
export class OverBudget extends XenoError {}
/** The grant doesn't allow this harness, act or edit. */
export class Denied extends XenoError {}
/** A resumed run made a different call from the one in its journal. */
export class Diverged extends XenoError {}
/** An act without a key was cut off, so nobody knows whether it happened. */
export class Ambiguous extends XenoError {}
export class ActFailed extends XenoError {}
export class WaitTimeout extends XenoError {}
/** The harness ended the turn without an answer; `kind` says why. */
export class HarnessFailure extends XenoError {
  kind: FailureKind;
  constructor(kind: FailureKind, message: string) {
    super(message);
    this.kind = kind;
  }
}

export type SavedError = { name: string; message: string; kind?: FailureKind };
export const save = (e: any): SavedError => ({ name: e?.name ?? "Error", message: String(e?.message ?? e), ...(e?.kind && { kind: e.kind }) });

const plain = { OverBudget, Denied, Diverged, Ambiguous, ActFailed, WaitTimeout };
export function revive(s: SavedError, key: string): XenoError {
  const e = s.name === "HarnessFailure" ? new HarnessFailure(s.kind!, s.message) : new (plain[s.name as keyof typeof plain] ?? XenoError)(s.message);
  e.key = key;
  return e;
}
