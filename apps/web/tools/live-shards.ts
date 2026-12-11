/**
 * The parts of `e2e:live` (`playwright.live.config.ts`).
 *
 * `FVOCI_LIVE_SHARD=2/3` runs the second of three parts: a run of its own, on
 * servers and a database of its own, so that the parts run side by side, each
 * on a runner in CI (`.github/workflows/ci.yml`, `web-e2e-live`). Playwright's
 * own `--shard` does not cut this run: it cuts the projects nothing depends
 * on, and every part with one of their tests would run the long project they
 * wait for whole.
 */
export interface Shard {
  /** Which part, from 1. */
  readonly index: number;
  /** Of how many. */
  readonly total: number;
}

/** `2/3` is the second of three; unset or empty is the whole run. Anything else stops it. */
export function parseShard(value: string | undefined): Shard | undefined {
  if (!value) return undefined;
  const [, index, total] = /^(\d+)\/(\d+)$/.exec(value)?.map(Number) ?? [];
  if (!index || !total || index > total) {
    throw new Error(`FVOCI_LIVE_SHARD is ${JSON.stringify(value)}: it is <part>/<parts>, as 2/3`);
  }
  return { index, total };
}

/**
 * The files of a part: every `total`-th of the names in their order, from the
 * `index`-th. The files of a part keep the order they have in the whole run,
 * and a new file moves the others by one place at most.
 */
export function partOf(files: readonly string[], shard: Shard): string[] {
  return files.toSorted().filter((_file, at) => at % shard.total === shard.index - 1);
}
