/**
 * The pages a signed-out reader opens past the entry: the build pins the strings their
 * own modules name by the pages that name them, and its guard fails a build where such a
 * page reaches a signed-in host, the strings after sign-in, or those only lazy code names.
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import type { Rolldown } from 'vite';
import { afterAll, describe, expect, it } from 'vitest';

import { verifyChunkIsolation, type ChunkGraphNode } from '../../tools/build/chunk-isolation.ts';
import {
  namedBy,
  placeSignedOutStrings,
  signedOutStrings,
} from '../../tools/build/signed-out-strings.ts';

import { linkPageChunks } from './link-pages.ts';

/** What the guard says of the signed-out pages alone. */
const signedOutProblems = (graph: readonly ChunkGraphNode[]): string[] =>
  verifyChunkIsolation(graph).filter((problem) => problem.includes('signed-out page'));

/** The pages' graph, with the chunk of each of `pages` importing `imported` as well. */
function importing(pages: readonly string[], ...imported: string[]): ChunkGraphNode[] {
  return [
    ...linkPageChunks(0x40).map((node) =>
      pages.some((page) => node.fileName.startsWith(`static/${page}-`))
        ? { ...node, imports: [...node.imports, ...imported] }
        : node,
    ),
    ...imported.map((fileName) => ({ fileName, imports: [], moduleIds: [] })),
  ];
}

describe('the guard of the pages a signed-out reader opens', () => {
  it('passes the pages on their own strings', () => {
    expect(signedOutProblems(linkPageChunks(0x40))).toEqual([]);
    const own = 'static/i18n-open-0a1b2c-0000000000000050.js';
    expect(signedOutProblems(importing(['SharedJournalPage'], own))).toEqual([]);
  });

  it('fails the readers of the first graph, on a chunk of the strings after sign-in', () => {
    const after = 'static/i18n-0000000000000051.js';
    const readers = ['BookEntry', 'SharedJournalPage', 'SiteArticle'];
    expect(signedOutProblems(importing(readers, after))).toEqual(
      readers.map(
        (page) => `signed-out page "${page}" statically imports forbidden chunk "${after}"`,
      ),
    );
  });

  it('fails a reader on the R&R strings, or on a signed-in host it loads on demand', () => {
    const rnr = 'static/i18n-rnr-0000000000000052.js';
    const board = 'static/BoardPage-0000000000000053.js';
    expect(signedOutProblems(importing(['SharedApp'], rnr, board))).toEqual([
      `signed-out page "SharedApp" statically imports forbidden chunk "${rnr}"`,
      `signed-out page "SharedApp" statically imports forbidden chunk "${board}"`,
    ]);
  });

  it('fails a reader and a pre-auth page on the strings only lazy code names', () => {
    const lazy = 'static/i18n-lazy-abcdef-0000000000000056.js';
    expect(signedOutProblems(importing(['BookEntry'], lazy))).toEqual([
      `signed-out page "BookEntry" statically imports forbidden chunk "${lazy}"`,
    ]);
    const form = verifyChunkIsolation(importing(['FormEntry'], lazy));
    expect(form.filter((problem) => problem.includes(lazy))).toEqual([
      `pre-auth chunk "FormEntry" statically imports forbidden chunk "${lazy}"`,
    ]);
  });

  it('fails a pre-auth page, not the signed-in router, on what it names on demand', () => {
    const after = 'static/i18n-0000000000000057.js';
    const later = 'static/Later-0000000000000058.js';
    const app = { fileName: 'static/App-0000000000000059.js', imports: [], moduleIds: [] };
    const naming = (page: string): ChunkGraphNode[] => [
      ...[...linkPageChunks(0x40), app].map((node) =>
        node.fileName.startsWith(`static/${page}-`) ? { ...node, dynamicImports: [later] } : node,
      ),
      { fileName: later, imports: [after], moduleIds: [] },
      { fileName: after, imports: [], moduleIds: [] },
    ];
    const about = (graph: ChunkGraphNode[]) =>
      verifyChunkIsolation(graph).filter((problem) => problem.includes(after));
    expect(about(naming('FormEntry'))).toEqual([
      `pre-auth chunk "FormEntry" names on demand forbidden chunk "${after}"`,
    ]);
    expect(about(naming('App'))).toEqual([]);
  });

  it('finds a page by its source module, in whatever chunk holds it, and fails without it', () => {
    const after = 'static/i18n-0000000000000054.js';
    const merged = importing(['SiteArticle'], after).map((node) =>
      node.fileName.startsWith('static/SiteArticle-')
        ? { ...node, fileName: 'static/BodyView-0000000000000055.js' }
        : node,
    );
    expect(signedOutProblems(merged)).toEqual([
      `signed-out page "SiteArticle" statically imports forbidden chunk "${after}"`,
    ]);
    const without = linkPageChunks(0x40).filter(
      (node) => !node.fileName.startsWith('static/SiteArticle-'),
    );
    expect(verifyChunkIsolation(without)).toContain(
      'missing the chunk of signed-out page "SiteArticle" (src/lib/features/public-site/SiteArticle.svelte)',
    );
  });
});

describe('the strings of the pages a signed-out reader opens', () => {
  const webRoot = mkdtempSync(path.join(tmpdir(), 'signed-out-strings-'));
  afterAll(() => {
    rmSync(webRoot, { recursive: true, force: true });
  });
  const messages = path.join(webRoot, 'src/lib/i18n/paraglide/messages');
  const sourceOf = (file: string, text: string): string => {
    const at = path.join(webRoot, file);
    mkdirSync(path.dirname(at), { recursive: true });
    writeFileSync(at, text);
    return at;
  };
  // Page A names `a` and, through a helper it imports, `both`; page B names `both` and
  // `b`; the host's module names `host`, and no page imports it.
  const pageA = sourceOf('src/a/PageA.svelte', "{m.a()} {m['Dotted.key']()}");
  const helper = sourceOf('src/a/helper.ts', 'export const said = () => m.both();');
  const pageB = sourceOf('src/b/PageB.svelte', '{m.both()} {m.b()} <!-- {m.host()} -->');
  const host = sourceOf('src/b/host.ts', 'export const told = () => m.host();');
  const barrel = path.join(webRoot, 'src/lib/i18n/paraglide/messages.js');
  const message = (key: string): string => path.join(messages, `${key}.js`);
  const exportsOf: Record<string, string[]> = {
    [message('a')]: ['a'],
    [message('both')]: ['both'],
    [message('b')]: ['b'],
    [message('host')]: ['host'],
    [message('dotted_key')]: ['dotted_key', 'Dotted.key'],
  };
  const imports: Record<string, string[]> = {
    [pageA]: [helper, barrel],
    [helper]: [barrel],
    [pageB]: [barrel],
    [host]: [barrel],
    [path.join(messages, '_index.js')]: Object.keys(exportsOf),
  };
  const ctx = {
    getModuleInfo: (id: string) =>
      id in imports || id in exportsOf
        ? ({ id, importedIds: imports[id] ?? [], exports: exportsOf[id] ?? [] } as never)
        : null,
  } satisfies Rolldown.ChunkingContext;
  const pages = [
    { name: 'PageA', source: 'src/a/PageA.svelte' },
    { name: 'PageB', source: 'src/b/PageB.svelte' },
  ];

  it('puts each message in the chunk of the set of pages whose modules name it', () => {
    const { chunkOf, keysOf } = placeSignedOutStrings(webRoot, ctx, pages, null);
    expect([...(keysOf.get('PageA')?.keys() ?? [])].sort()).toEqual(['Dotted.key', 'a', 'both']);
    expect(keysOf.get('PageA')?.get('both')).toBe(helper);
    expect([...(keysOf.get('PageB')?.keys() ?? [])].sort()).toEqual(['b', 'both']);
    const onlyA = chunkOf.get(message('a'));
    expect(onlyA).toMatch(/^i18n-open-[0-9a-f]{6}$/);
    expect(chunkOf.get(message('dotted_key'))).toBe(onlyA);
    const shared = chunkOf.get(message('both'));
    const onlyB = chunkOf.get(message('b'));
    expect(new Set([onlyA, shared, onlyB]).size).toBe(3);
    expect(chunkOf.has(message('host'))).toBe(false);
  });

  it('leaves a message no page names to the groups after it, and fails on a page not in the graph', () => {
    const name = signedOutStrings(webRoot, pages, null);
    expect(name(message('host'), ctx)).toBeNull();
    expect(name(message('b'), ctx)).toBe(
      placeSignedOutStrings(webRoot, ctx, pages, null).chunkOf.get(message('b')),
    );
    const gone = [...pages, { name: 'PageC', source: 'src/c/PageC.svelte' }];
    expect(() => placeSignedOutStrings(webRoot, ctx, gone, null)).toThrow(
      'signed-out strings: no module src/c/PageC.svelte for page "PageC"',
    );
  });

  it('keeps in a group the messages a page without a session names, and leaves the rest', () => {
    const name = namedBy(webRoot, 'i18n-auth', pages);
    for (const key of ['a', 'both', 'b', 'dotted_key']) {
      expect(name(message(key), ctx)).toBe('i18n-auth');
    }
    expect(name(message('host'), ctx)).toBeNull();
    expect(namedBy(webRoot, 'i18n-auth', pages.slice(1))(message('a'), ctx)).toBeNull();
  });

  it('puts what the shell names as well in a chunk of its own, the same for every page', () => {
    // The shell is the host's module, which names `host`, here named by page B too.
    const shell = { name: 'Shell', source: 'src/b/host.ts' };
    const withHost = [
      pages[0] ?? { name: '', source: '' },
      { name: 'PageB', source: 'src/b/PageHost.svelte' },
    ];
    sourceOf('src/b/PageHost.svelte', '{m.both()} {m.b()} {m.host()}');
    imports[path.join(webRoot, 'src/b/PageHost.svelte')] = [barrel];
    const { chunkOf } = placeSignedOutStrings(webRoot, ctx, withHost, shell);
    const shells = chunkOf.get(message('host'));
    expect(shells).toMatch(/^i18n-open-[0-9a-f]{6}$/);
    expect(placeSignedOutStrings(webRoot, ctx, withHost, null).chunkOf.get(message('host'))).toBe(
      placeSignedOutStrings(webRoot, ctx, withHost, null).chunkOf.get(message('b')),
    );
    expect(new Set([shells, chunkOf.get(message('b')), chunkOf.get(message('both'))]).size).toBe(3);
  });
});
