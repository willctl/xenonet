import { OverBudget } from "./errors.ts";

// A pool of tokens. A call holds an estimate before it starts and settles for what it used, so
// calls running side by side can't each see the same tokens as free. A child with its own limit
// holds all of it from its parent; one without draws on the parent's pool.
export class Budget {
  readonly limit: number;
  spent = 0;
  held = 0;
  #running = 0;
  #waiting: (() => void)[] = [];
  #parent?: Budget;

  constructor(limit: number, parent?: Budget) {
    this.limit = limit;
    this.#parent = parent;
    if (!(limit >= 0)) throw new OverBudget(`a budget can't be ${limit} tokens`);
    if (parent) {
      if (parent.free < limit) throw new OverBudget(`asked to set aside ${limit} tokens, and ${parent.free} are free`);
      parent.held += limit;
    }
  }

  get free(): number {
    return Math.max(0, this.limit - this.spent - this.held);
  }

  /** Waits while calls in flight may still give tokens back, and refuses only when none can. */
  async hold(n: number): Promise<void> {
    while (this.free < n) {
      if (this.#running === 0) throw new OverBudget(`the call needs ${n} tokens set aside, and ${this.free} of ${this.limit} are left`);
      await new Promise<void>((r) => this.#waiting.push(r));
    }
    this.held += n;
    this.#running++;
  }

  settle(n: number, used: number): void {
    this.held -= n;
    this.#running--;
    this.#spend(used);
    for (const go of this.#waiting.splice(0)) go();
  }

  // What goes past a child's own limit comes out of its parent, so the parent's count stays true.
  #spend(used: number): void {
    const past = Math.max(0, this.spent - this.limit);
    this.spent += used;
    const more = Math.max(0, this.spent - this.limit) - past;
    if (more > 0 && this.#parent) this.#parent.#spend(more);
  }

  /** Gives what a child didn't spend back to its parent. */
  close(): void {
    if (!this.#parent) return;
    this.#parent.held -= this.limit;
    this.#parent.#spend(Math.min(this.spent, this.limit));
    for (const go of this.#parent.#waiting.splice(0)) go();
    this.#parent = undefined;
  }
}
