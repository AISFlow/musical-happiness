/**
 * The strings only lazy code names: each goes in its family's chunk, and the build's gate
 * fails a closure that leaves that code out and holds one of them.
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { afterAll, describe, expect, it } from 'vitest';

import { lazyStringLeaks, type ChunkGraphNode } from '../../tools/build/chunk-isolation.ts';
import {
  lazyStringChunks,
  lazyStrings,
  MESSAGES,
  type LazyString,
} from '../../tools/build/lazy-strings.ts';

describe('the strings only lazy code names', () => {
  const webRoot = mkdtempSync(path.join(tmpdir(), 'lazy-strings-'));
  afterAll(() => {
    rmSync(webRoot, { recursive: true, force: true });
  });
  const write = (file: string, text: string): void => {
    mkdirSync(path.dirname(path.join(webRoot, file)), { recursive: true });
    writeFileSync(path.join(webRoot, file), text);
  };
  const message = (key: string): string => `${MESSAGES}${key}.js`;
  for (const key of ['own', 'shared', 'state', 'opener', 'mixed', 'apart', 'other']) {
    write(message(key), `export const ${key} = () => '${key}';\n`);
  }
  write(message('dotted'), `const dotted = () => 'd';\nexport { dotted as "Lazy.dotted" }\n`);
  // A feature with an opener and a module kept elsewhere, a lazy-split module that shares a
  // string with it, a second feature on its own, and a module that is not lazy at all.
  write('src/feature/Page.svelte', "{m.own()} {m.shared()} {m['Lazy.dotted']()}");
  write('src/feature/Opener.svelte', '{m.opener()}');
  write('src/kept/elsewhere.ts', 'export const word = () => m.mixed();');
  write('src/state/split.svelte.ts', 'export const words = [m.shared(), m.state()];');
  write('src/other/View.svelte', '{m.other()}');
  write('src/app/Shell.svelte', '{m.mixed()} {m.apart()}');
  const code = {
    features: [
      { directory: 'src/feature/', opens: ['Opener.svelte'], elsewhere: ['src/kept/elsewhere.ts'] },
      { directory: 'src/other/', opens: [] },
    ],
    split: ['src/state/split.svelte.ts'],
  };

  it('finds them by the lazy code that names them, in one chunk for each family', () => {
    const strings = lazyStrings(webRoot, code);
    expect([...strings.keys()].sort()).toEqual(
      ['dotted', 'other', 'own', 'shared', 'state'].map(message),
    );
    expect(strings.get(message('shared'))?.units).toEqual([
      'src/feature/',
      'src/state/split.svelte.ts',
    ]);
    expect(strings.get(message('state'))?.units).toEqual(['src/state/split.svelte.ts']);
    const family = strings.get(message('own'))?.chunk;
    expect(family).toMatch(/^i18n-lazy-[0-9a-f]{6}$/);
    expect(strings.get(message('state'))?.chunk).toBe(family);
    expect(strings.get(message('dotted'))?.chunk).toBe(family);
    expect(strings.get(message('other'))?.chunk).not.toBe(family);
  });

  it('names a string’s module by its family, and leaves an opener’s, or one a module outside lazy code names', () => {
    const name = lazyStringChunks(webRoot, code);
    const id = (key: string): string => `${path.join(webRoot, message(key))}?v=1`;
    expect(name(id('state'), {} as never)).toBe(
      lazyStrings(webRoot, code).get(message('own'))?.chunk,
    );
    for (const key of ['opener', 'mixed', 'apart']) expect(name(id(key), {} as never)).toBeNull();
  });
});

describe('the guard of the strings only lazy code names', () => {
  const feature = 'src/lib/features/library/';
  const split = 'src/lib/state/library.svelte.ts';
  const lazy = new Map<string, LazyString>([
    [message('library_untitled'), { chunk: 'i18n-lazy-000001', units: [feature] }],
    [message('library_check_identifier'), { chunk: 'i18n-lazy-000001', units: [split] }],
  ]);
  function message(key: string): string {
    return `${MESSAGES}${key}.js`;
  }
  /** `host` importing a chunk of strings that holds `keys`. */
  const graph = (host: string, ...keys: string[]): ChunkGraphNode[] => [
    {
      fileName: `static/${host}-0000000000000001.js`,
      imports: ['static/i18n-00000000000000a1.js'],
      moduleIds: [],
    },
    {
      fileName: 'static/i18n-00000000000000a1.js',
      imports: [],
      moduleIds: keys.map((key) => `/repo/apps/web/${message(key)}`),
    },
  ];
  const leaks = (chunks: ChunkGraphNode[]): string[] =>
    lazyStringLeaks(chunks, new Map(chunks.map((chunk) => [chunk.fileName, chunk])), lazy);

  it('fails the shell on a lazy feature’s string, and the board on a lazy-split module’s', () => {
    expect(leaks(graph('WorkspaceShellHost', 'library_untitled'))).toEqual([
      `"WorkspaceShellHost" static closure holds "${message('library_untitled')}", named only by ${feature}, via "static/i18n-00000000000000a1.js"`,
    ]);
    expect(leaks(graph('BoardPage', 'library_check_identifier'))).toHaveLength(1);
  });

  it('passes a lazy-split module’s string where that module may be, and a string others name', () => {
    expect(leaks(graph('OrgHost', 'library_check_identifier'))).toEqual([]);
    expect(leaks(graph('WorkspaceShellHost', 'board_title'))).toEqual([]);
  });
});
