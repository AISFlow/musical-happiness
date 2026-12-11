/**
 * What makes the fonts the same wherever they are built: downloads pinned by a digest and
 * tried again when the network fails, and an output held to output.lock.json.
 */
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { inputDigest } from '../../tools/fonts/build.ts';
import { FAMILIES } from '../../tools/fonts/families.ts';
import { fetchPinned, WAITS_MS } from '../../tools/fonts/fetch.ts';
import lock from '../../tools/fonts/output.lock.json' with { type: 'json' };

const BYTES = Buffer.from('a font');
const pinned = {
  url: 'https://fonts.example/a.ttf',
  sha256: createHash('sha256').update(BYTES).digest('hex'),
};
const answer = (status: number): Response =>
  new Response(status === 200 ? BYTES : null, { status });

describe('a pinned download', () => {
  let cache: string;
  let waits: number[];
  const wait = (ms: number): Promise<void> => {
    waits.push(ms);
    return Promise.resolve();
  };
  beforeEach(() => {
    cache = mkdtempSync(path.join(tmpdir(), 'fvoci-fonts-'));
    waits = [];
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
  });
  afterEach(() => {
    rmSync(cache, { recursive: true, force: true });
    vi.restoreAllMocks();
  });

  it('is tried again after a lost connection and a failing server, each wait longer than the last', async () => {
    const get = vi
      .fn<typeof fetch>()
      .mockRejectedValueOnce(new TypeError('fetch failed'))
      .mockResolvedValueOnce(answer(503))
      .mockResolvedValueOnce(answer(429))
      .mockResolvedValueOnce(answer(200));
    expect(await fetchPinned('a.ttf', pinned, { fetch: get, wait, cache })).toEqual(BYTES);
    expect(waits).toEqual([...WAITS_MS]);
    expect(waits).toEqual([...waits].sort((a, b) => a - b));

    // Kept, by its digest: the next build asks the network for nothing.
    const none = vi.fn<typeof fetch>();
    expect(await fetchPinned('a.ttf', pinned, { fetch: none, wait, cache })).toEqual(BYTES);
    expect(none).not.toHaveBeenCalled();
  });

  it('fails once the tries are used up, with what the last one said', async () => {
    const get = vi.fn<typeof fetch>().mockResolvedValue(answer(502));
    await expect(fetchPinned('a.ttf', pinned, { fetch: get, wait, cache })).rejects.toThrow(
      'HTTP 502',
    );
    expect(get).toHaveBeenCalledTimes(WAITS_MS.length + 1);
  });

  it('takes a refusal, and other bytes than the pinned ones, as the answer', async () => {
    const gone = vi.fn<typeof fetch>().mockResolvedValue(answer(404));
    await expect(fetchPinned('a.ttf', pinned, { fetch: gone, wait, cache })).rejects.toThrow(
      'HTTP 404',
    );
    expect(gone).toHaveBeenCalledTimes(1);

    const other = vi.fn<typeof fetch>().mockResolvedValue(new Response('another font'));
    await expect(fetchPinned('a.ttf', pinned, { fetch: other, wait, cache })).rejects.toThrow(
      /SHA-256 is [0-9a-f]{64}, expected/,
    );
    expect(other).toHaveBeenCalledTimes(1);
    expect(waits).toEqual([]);
  });
});

describe('the lock of the fonts built by default', () => {
  const files: Record<string, string> = lock.files;

  it('holds a SHA-256 for the rules of every family, for a font of each of its sources, and for the licences', () => {
    for (const family of FAMILIES.filter((each) => each.use === 'stack')) {
      expect(files).toHaveProperty([`faces-${family.id}.css`]);
      for (const { source } of family.sources) {
        expect(Object.keys(files).some((file) => file.startsWith(`${source}-`))).toBe(true);
      }
    }
    expect(files).toHaveProperty(['licenses.json']);
    // And the versions of what cut them, the subsetter first.
    expect(Object.keys(lock.cutWith)).toEqual([
      'subset-font',
      'harfbuzzjs',
      'fontverter',
      'wawoff2',
    ]);
    for (const version of Object.values(lock.cutWith)) expect(version).toMatch(/^\d+\.\d+\.\d+/);
    for (const [file, digest] of Object.entries(files)) {
      expect(file).toMatch(/\.(?:woff2|css)$|^licenses\.json$/);
      expect(digest).toMatch(/^[0-9a-f]{64}$/);
    }
  });

  it('is no input of the build: writing it leaves what was built up to date', () => {
    const tool = mkdtempSync(path.join(tmpdir(), 'fonts-tool-'));
    try {
      mkdirSync(path.join(tool, 'charsets'));
      writeFileSync(path.join(tool, 'sources.json'), '{}');
      writeFileSync(path.join(tool, 'charsets', 'common.txt'), 'abc');
      writeFileSync(path.join(tool, 'output.lock.json'), '{"files":{}}');
      const built = inputDigest(FAMILIES, tool);
      writeFileSync(path.join(tool, 'output.lock.json'), '{"files":{"a.woff2":"00"}}');
      expect(inputDigest(FAMILIES, tool)).toBe(built);
      // What does make the output is seen, in a folder of the tool too.
      writeFileSync(path.join(tool, 'charsets', 'common.txt'), 'abcd');
      expect(inputDigest(FAMILIES, tool)).not.toBe(built);
    } finally {
      rmSync(tool, { recursive: true, force: true });
    }
  });
});
