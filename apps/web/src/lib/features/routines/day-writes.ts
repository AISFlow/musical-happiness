/**
 * The writes of one day of a routine, one after another: a tap that checks a
 * day and the next that unchecks it reach the server in that order, and only
 * the answer to the last asked for is shown, so a late answer never undoes a
 * newer tap. What the last tap of each day wrote (`P`) is kept while its
 * write is on its way, for a read answered meanwhile to show it again.
 */

export type WriteOutcome<T> =
  | { readonly ok: true; readonly value: T; readonly latest: boolean }
  | { readonly ok: false; readonly error: unknown; readonly latest: boolean };

export class DayWrites<P = undefined> {
  readonly #tails = new Map<string, Promise<unknown>>();
  readonly #turns = new Map<string, number>();
  readonly #tapped = new Map<string, P>();

  /** What the last tap of each day on its way wrote. */
  tapped(): IterableIterator<P> {
    return this.#tapped.values();
  }

  /** Sends `send` once the writes of `key` asked for before it are answered. */
  async run<T>(key: string, tapped: P, send: () => Promise<T>): Promise<WriteOutcome<T>> {
    const turn = (this.#turns.get(key) ?? 0) + 1;
    this.#turns.set(key, turn);
    this.#tapped.set(key, tapped);
    const before = this.#tails.get(key) ?? Promise.resolve();
    const sent = before.then(send, send);
    this.#tails.set(key, sent);
    const latest = () => this.#turns.get(key) === turn;
    try {
      return { ok: true, value: await sent, latest: latest() };
    } catch (error) {
      return { ok: false, error, latest: latest() };
    } finally {
      if (this.#tails.get(key) === sent) this.#tails.delete(key);
      if (latest()) this.#tapped.delete(key);
    }
  }
}
