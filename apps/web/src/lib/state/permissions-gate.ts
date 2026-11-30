/**
 * Monotonic ordering and in-flight settlement for `myPermissions` reads on
 * `TreeContainer` (`load()`, `refresh()`, and live `refreshPermissions()`).
 *
 * Every `myPermissions` call allocates a sequence number via `nextSeq()` before
 * starting. `take(permissions, seq)` applies a response only when
 * `seq > appliedSeq`, preventing stale `load()` or out-of-order
 * `refreshPermissions()` responses from overwriting newer permissions while
 * still allowing `load()` to apply its fresh permissions when a concurrent
 * `refreshPermissions()` is still in flight. `pendingAfter(seq)` lets `load()`
 * and `refresh()` await any newer in-flight `refreshPermissions()` before
 * exposing `'ready'` state.
 */
import type { ContainerPermissions } from './authority-types.ts';

export interface PermissionsGateHost {
  read(): Promise<ContainerPermissions>;
  isClosed(): boolean;
  currentReading(): number;
  apply(permissions: ContainerPermissions): void;
}

export class PermissionsGate {
  readonly #host: PermissionsGateHost;
  #requestSeq = 0;
  #appliedSeq = 0;
  #pending: Promise<void> | undefined;

  constructor(host: PermissionsGateHost) {
    this.#host = host;
  }

  nextSeq(): number {
    this.#requestSeq += 1;
    return this.#requestSeq;
  }

  take(permissions: ContainerPermissions, seq: number): void {
    if (seq <= this.#appliedSeq) return;
    this.#appliedSeq = seq;
    this.#host.apply(permissions);
  }

  pendingAfter(seq: number): Promise<void> | undefined {
    if (this.#requestSeq <= seq || this.#pending === undefined) return undefined;
    return this.#settleAfter(seq);
  }

  async #settleAfter(seq: number): Promise<void> {
    while (this.#requestSeq > seq && this.#pending !== undefined) {
      const current = this.#pending;
      await current;
      if (this.#pending === current) break;
    }
  }

  refresh(): Promise<void> {
    const seq = this.nextSeq();
    const reading = this.#host.currentReading();
    const run = (async () => {
      try {
        const permissions = await this.#host.read();
        if (!this.#host.isClosed() && reading === this.#host.currentReading()) {
          this.take(permissions, seq);
        }
      } catch {
        // Handled on next load/refresh if access ended.
      }
    })().finally(() => {
      if (this.#pending === run) this.#pending = undefined;
    });
    this.#pending = run;
    return run;
  }
}
