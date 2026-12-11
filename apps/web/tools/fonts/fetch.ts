/** Pinned downloads: a file is only used when its SHA-256 is the recorded one. */
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';

export interface Pinned {
  url: string;
  sha256: string;
}

/**
 * Downloads go under `target/` of the repository: it is ignored by git, shared
 * by every checkout step, and on disk (the system temporary directory may be
 * memory).
 */
export const CACHE_DIRECTORY = path.resolve(
  import.meta.dirname,
  '../../../../target/web-fonts/src',
);

const sha256 = (data: Buffer): string => createHash('sha256').update(data).digest('hex');

/** How long to wait before each further try of a download: three more, then it has failed. */
export const WAITS_MS: readonly number[] = [1_000, 4_000, 16_000];

/** An answer another try would not change. */
class Refused extends Error {}

export interface Fetching {
  fetch?: typeof fetch;
  wait?: (ms: number) => Promise<void>;
  /** Where verified downloads are kept. */
  cache?: string;
}

const sleep = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/**
 * The bytes at `url`. A connection that fails, a server's own failure (5xx) and "slow
 * down" (408, 429) are tried again after a wait, each longer than the last; any other
 * refusal is the answer.
 */
async function download(url: string, get: typeof fetch, wait: Fetching['wait']): Promise<Buffer> {
  for (let attempt = 0; ; attempt += 1) {
    try {
      const response = await get(url);
      if (response.ok) return Buffer.from(await response.arrayBuffer());
      const again = response.status >= 500 || response.status === 408 || response.status === 429;
      throw new (again ? Error : Refused)(`${url}: HTTP ${response.status}`);
    } catch (error) {
      const after = WAITS_MS[attempt];
      if (error instanceof Refused || after === undefined) throw error;
      console.warn(`fonts: ${error instanceof Error ? error.message : url}; again in ${after} ms`);
      await (wait ?? sleep)(after);
    }
  }
}

/** Returns the pinned file, from the cache or the network. */
export async function fetchPinned(
  cacheName: string,
  pinned: Pinned,
  { fetch: get = fetch, wait, cache = CACHE_DIRECTORY }: Fetching = {},
): Promise<Buffer> {
  const cached = path.join(cache, cacheName);
  if (existsSync(cached)) {
    const data = readFileSync(cached);
    if (sha256(data) === pinned.sha256) return data;
  }
  const data = await download(pinned.url, get, wait);
  const actual = sha256(data);
  // Not tried again: the address is pinned to a commit, and says the same every time.
  if (actual !== pinned.sha256) {
    throw new Error(`${pinned.url}: SHA-256 is ${actual}, expected ${pinned.sha256}`);
  }
  mkdirSync(cache, { recursive: true });
  writeFileSync(cached, data);
  return data;
}
