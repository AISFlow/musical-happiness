/**
 * The parts of `e2e:live` (`tools/live-shards.ts`, `playwright.live.config.ts`):
 * every test file runs in exactly one part, and CI runs every part.
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { afterEach, describe, expect, it, vi } from 'vitest';

import { parseShard, partOf } from '../../tools/live-shards.ts';

const WEB = path.resolve(import.meta.dirname, '../..');
const SPECS = readdirSync(path.join(WEB, 'e2e-live')).filter((name) => name.endsWith('.spec.ts'));

type Projects = Record<string, { testMatch?: unknown; testIgnore?: unknown }>;

/** The projects of the live run for a value of `FVOCI_LIVE_SHARD`, and the servers it starts. */
async function liveRun(shard: string): Promise<{ projects: Projects; servers: number }> {
  vi.stubEnv('FVOCI_LIVE_SHARD', shard);
  vi.stubEnv('FVOCI_LIVE_SUITE', '');
  vi.resetModules();
  const { default: config } = await import('../../playwright.live.config.ts');
  const servers: readonly unknown[] = [config.webServer].flat();
  const projects: Projects = {};
  for (const project of config.projects ?? []) projects[project.name ?? ''] = project;
  return { projects, servers: servers.length };
}

/** The files a part's `desktop` names, without the folders before them. */
const namedFiles = (projects: Projects): string[] =>
  (projects.desktop?.testMatch as string[]).map((glob) => glob.replace('**/e2e-live/', ''));

afterEach(() => {
  vi.unstubAllEnvs();
});

describe('a part of the files', () => {
  it('is every n-th of them in their order, so that the parts have each file once', () => {
    const files = ['d', 'b', 'e', 'a', 'c'];
    expect(partOf(files, { index: 1, total: 2 })).toEqual(['a', 'c', 'e']);
    expect(partOf(files, { index: 2, total: 2 })).toEqual(['b', 'd']);
    expect(partOf(files, { index: 1, total: 1 })).toEqual(['a', 'b', 'c', 'd', 'e']);
    expect(partOf(['a'], { index: 2, total: 2 })).toEqual([]);
  });

  it('is named as `2/3`; unset is the whole run, and anything else stops it', () => {
    expect(parseShard('2/3')).toEqual({ index: 2, total: 3 });
    expect(parseShard(undefined)).toBeUndefined();
    expect(parseShard('')).toBeUndefined();
    for (const wrong of ['0/3', '4/3', '1/0', '2', '2/3/4', 'a/b', '-1/3', '1.5/3']) {
      expect(() => parseShard(wrong), wrong).toThrow('FVOCI_LIVE_SHARD');
    }
  });
});

describe('the live run in parts', () => {
  it('whole, has every project and the three servers', async () => {
    const { projects, servers } = await liveRun('');
    expect(Object.keys(projects)).toEqual([
      'first-use',
      'desktop',
      'sso',
      'organizations',
      'verifying',
    ]);
    expect(projects.desktop?.testMatch).toBeUndefined();
    expect(servers).toBe(3);
  });

  it.each([2, 3, 4])('in %i parts, runs each file of `desktop` in one part', async (total) => {
    const whole = (await liveRun('')).projects.desktop?.testIgnore as RegExp[];
    const desktop = SPECS.filter((name) => !whole.some((other) => other.test(name))).toSorted();
    const dealt: string[] = [];
    for (let index = 1; index <= total; index += 1) {
      const { projects, servers } = await liveRun(`${index}/${total}`);
      const mine = namedFiles(projects);
      expect(mine.length, `part ${index}`).toBeGreaterThan(desktop.length / total - 1);
      dealt.push(...mine);
      // Every part starts on a server nobody has used; the second group of servers is
      // the first part's, and the tests that close the organization to passwords the last's.
      expect(Object.keys(projects), `part ${index}`).toEqual([
        'first-use',
        'desktop',
        ...(index === total ? ['sso'] : []),
        ...(index === 1 ? ['organizations', 'verifying'] : []),
      ]);
      expect(servers, `part ${index}`).toBe(index === 1 ? 3 : 1);
    }
    expect(dealt.toSorted()).toEqual(desktop);
  });

  it('is run by CI in every part of the number it names', () => {
    const workflow = readFileSync(path.join(WEB, '../../.github/workflows/ci.yml'), 'utf8');
    const job = /\n {2}web-e2e-live:\n[\s\S]*?\n {2}[a-z-]+:\n/.exec(workflow)?.[0] ?? '';
    const parts = /shard: \[([\d, ]+)\]/.exec(job)?.[1]?.split(', ').map(Number) ?? [];
    const total = Number(/FVOCI_LIVE_SHARD: \$\{\{ matrix\.shard \}\}\/(\d+)/.exec(job)?.[1]);
    expect(parts.length).toBeGreaterThan(1);
    expect(parts).toEqual(Array.from({ length: total }, (_one, at) => at + 1));
  });
});
