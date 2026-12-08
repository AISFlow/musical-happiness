/**
 * The writes of one routine, one after another: writes to different days or a
 * metadata patch for the same routine reach the server in the order tapped, so
 * a late answer never overwrites a newer tap or patch. Each pending day's last
 * tap (`P`) is kept by its own `itemKey` while its write is on its way, for a
 * read or earlier response settled meanwhile to re-apply it.
 */

export type WriteOutcome<T, P = undefined> =
  | {
      readonly ok: true;
      readonly value: T;
      readonly latest: boolean;
      readonly itemLatest: boolean;
      readonly tapped: P | undefined;
    }
  | {
      readonly ok: false;
      readonly error: unknown;
      readonly latest: boolean;
      readonly itemLatest: boolean;
      readonly tapped: P | undefined;
    };

export class DayWrites<P = undefined> {
  readonly #tails = new Map<string, Promise<unknown>>();
  readonly #turns = new Map<string, number>();
  readonly #itemTurns = new Map<string, number>();
  readonly #tapped = new Map<string, P>();
  readonly #reload = new Set<string>();

  /** What the last tap of each day on its way wrote. */
  tapped(): IterableIterator<P> {
    return this.#tapped.values();
  }

  /** Marks `key` to trigger a full reload once its queued writes finish. */
  markReload(key: string): void {
    this.#reload.add(key);
  }

  /** Takes and clears the pending reload flag for `key`. */
  takeReload(key: string): boolean {
    return this.#reload.delete(key);
  }

  /** The pending optimistic snapshot for `itemKey`, while a write for it is in flight. */
  pending(itemKey: string): P | undefined {
    return this.#tapped.get(itemKey);
  }

  /** Updates the stored pending snapshot for `itemKey` when it is still in flight. */
  updatePending(itemKey: string, next: P): void {
    if (this.#tapped.has(itemKey)) this.#tapped.set(itemKey, next);
  }

  /**
   * Sends `send` once the writes of `key` asked for before it are answered.
   * When `tapped` is `undefined`, no optimistic day entry is recorded (for
   * example, a routine patch serialized on the same routine queue).
   */
  async run<T>(
    key: string,
    tapped: P,
    send: () => Promise<T>,
    itemKey = key,
  ): Promise<WriteOutcome<T, P>> {
    const turn = (this.#turns.get(key) ?? 0) + 1;
    this.#turns.set(key, turn);
    const hasTapped = tapped !== undefined;
    const itemTurn = hasTapped ? (this.#itemTurns.get(itemKey) ?? 0) + 1 : 0;
    if (hasTapped) {
      this.#itemTurns.set(itemKey, itemTurn);
      this.#tapped.set(itemKey, tapped);
    }
    const before = this.#tails.get(key) ?? Promise.resolve();
    const sent = before.then(send, send);
    this.#tails.set(key, sent);
    const latest = () => this.#turns.get(key) === turn;
    const itemLatest = () => !hasTapped || this.#itemTurns.get(itemKey) === itemTurn;
    try {
      const value = await sent;
      const settledTapped = hasTapped ? this.#tapped.get(itemKey) : undefined;
      return {
        ok: true,
        value,
        latest: latest(),
        itemLatest: itemLatest(),
        tapped: settledTapped,
      };
    } catch (error) {
      const settledTapped = hasTapped ? this.#tapped.get(itemKey) : undefined;
      return {
        ok: false,
        error,
        latest: latest(),
        itemLatest: itemLatest(),
        tapped: settledTapped,
      };
    } finally {
      if (this.#tails.get(key) === sent) this.#tails.delete(key);
      if (hasTapped && itemLatest()) {
        this.#tapped.delete(itemKey);
        this.#itemTurns.delete(itemKey);
      }
      if (latest()) this.#turns.delete(key);
    }
  }
}
