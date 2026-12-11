/**
 * Build-time chunk isolation and cycle gate (`fvoci:check-chunk-isolation`).
 *
 * Fails `vite build` if:
 *   (a) any static import cycle exists among emitted JS chunks (Tarjan SCC),
 *   (b) `index.html` `<link rel="modulepreload">` entries exceed `EXPECTED_BOOT_PRELOADS`,
 *   (c) pre-authentication entries (`App`, `SignInPage`, `InvitePage`, `AccountLeaving`, and
 *       the pages a mailed link or the sign-in form opens: `ResetPasswordApp`,
 *       `VerifyEmailApp`, `RevertEmailApp`, `ConfirmEmailApp`, and an intake form's
 *       `FormEntry`) statically reach `WorkspaceShellHost`, `BoardPage`, `OperatorAdminHost`,
 *       or a chunk of the strings after sign-in (`i18n-<hash>`, `i18n-rnr`), or a page a
 *       signed-out reader opens past the entry (`SIGNED_OUT_PAGES`: a booking page, a public
 *       link's readers, a published site's article), found by its source module, does, or
 *   (d) lazy-split UI modules leak back into `WorkspaceShellHost` or `BoardPage`'s
 *       static import closures, or
 *   (e) a lazy feature's folder (`LAZY_FEATURES`), or a module of it kept
 *       elsewhere, has a module in the boot's, a pre-auth entry's or
 *       `WorkspaceShellHost`'s closure, or one other than what opens it in
 *       `BoardPage`'s, `WikiPage`'s, `FileViewer`'s or `OrgHost`'s, or
 *   (f) one of those closures holds a string that only lazy code it leaves out names
 *       (`lazy-strings.ts`), given the web root to read the sources from.
 */
import { readFile } from 'node:fs/promises';
import path from 'node:path';

import type { Plugin } from 'vite';

import {
  EXPECTED_BOOT_PRELOADS,
  FORBIDDEN_IN_PREAUTH,
  FORBIDDEN_PREAUTH_MODULES,
  forbiddenWithoutSession,
  LAZY_FEATURES,
  LAZY_SPLIT_MODULES,
  PREAUTH_ENTRIES,
  SESSIONLESS_PAGES,
  SIGNED_OUT_PAGES,
} from './chunk-isolation-rules.ts';
import { lazyStrings, MESSAGES, type LazyString } from './lazy-strings.ts';

export {
  EXPECTED_BOOT_PRELOADS,
  FORBIDDEN_IN_PREAUTH,
  LAZY_FEATURES,
  LAZY_SPLIT_MODULES,
  PREAUTH_ENTRIES,
  SESSIONLESS_PAGES,
  SIGNED_OUT_PAGES,
};

export interface ChunkGraphNode {
  /** Output path relative to `outDir`, e.g. `static/App-0123456789abcdef.js`. */
  fileName: string;
  /** Direct static chunk imports (`OutputChunk.imports`). */
  imports: readonly string[];
  /** Bundled source/node_modules module IDs (`OutputChunk.moduleIds`). */
  moduleIds: readonly string[];
  /** Direct dynamic chunk imports (`OutputChunk.dynamicImports`): the chunk names each, and its static closure, to preload. */
  dynamicImports?: readonly string[];
}

/** Strips `static/` and `-[hash].js` from an emitted chunk path (`static/App-0123456789abcdef.js` -> `App`). */
export function chunkStem(fileName: string): string {
  const base = path.posix.basename(fileName.replaceAll('\\', '/'));
  return base.replace(/-[0-9a-fA-F]{8,}\.js$/, '').replace(/\.js$/, '');
}

/**
 * Finds every strongly connected component in the static chunk import graph
 * that forms a cycle (`scc.length > 1` or a self-import), via Tarjan's SCC.
 */
export function findChunkCycles(chunks: readonly ChunkGraphNode[]): string[][] {
  const byFile = new Map(chunks.map((chunk) => [chunk.fileName, chunk]));
  const indexByFile = new Map<string, number>();
  const lowlink = new Map<string, number>();
  const onStack = new Set<string>();
  const stack: string[] = [];
  const cycles: string[][] = [];
  let index = 0;

  const strongConnect = (file: string): void => {
    indexByFile.set(file, index);
    lowlink.set(file, index);
    index += 1;
    stack.push(file);
    onStack.add(file);

    const node = byFile.get(file);
    for (const target of node?.imports ?? []) {
      if (!byFile.has(target)) continue;
      if (!indexByFile.has(target)) {
        strongConnect(target);
        lowlink.set(file, Math.min(lowlink.get(file) ?? 0, lowlink.get(target) ?? 0));
      } else if (onStack.has(target)) {
        lowlink.set(file, Math.min(lowlink.get(file) ?? 0, indexByFile.get(target) ?? 0));
      }
    }

    if (lowlink.get(file) === indexByFile.get(file)) {
      const scc: string[] = [];
      let member: string | undefined;
      do {
        member = stack.pop();
        if (member !== undefined) {
          onStack.delete(member);
          scc.push(member);
        }
      } while (member !== undefined && member !== file);

      if (scc.length > 1 || (scc.length === 1 && node?.imports.includes(file))) {
        cycles.push(scc.reverse());
      }
    }
  };

  for (const chunk of chunks) {
    if (!indexByFile.has(chunk.fileName)) strongConnect(chunk.fileName);
  }
  return cycles;
}

function staticClosure(
  roots: readonly ChunkGraphNode[],
  byFile: ReadonlyMap<string, ChunkGraphNode>,
): ChunkGraphNode[] {
  const seen = new Set<string>();
  const queue = roots.map((root) => root.fileName);
  const visited: ChunkGraphNode[] = [];
  while (queue.length > 0) {
    const file = queue.shift();
    if (!file || seen.has(file)) continue;
    const node = byFile.get(file);
    if (!node) continue;
    seen.add(file);
    visited.push(node);
    for (const dep of node.imports) queue.push(dep);
  }
  return visited;
}

/**
 * What the chunks of `roots`' static closure name: that closure, and the static
 * closure of each chunk they import on demand, which they list to preload with it.
 */
function namedClosure(
  roots: readonly ChunkGraphNode[],
  byFile: ReadonlyMap<string, ChunkGraphNode>,
): ChunkGraphNode[] {
  const reached = staticClosure(roots, byFile);
  const dynamic = reached.flatMap((node) =>
    (node.dynamicImports ?? []).flatMap((file) => byFile.get(file) ?? []),
  );
  const named = new Map(reached.map((node) => [node.fileName, node]));
  for (const node of staticClosure(dynamic, byFile)) named.set(node.fileName, node);
  return [...named.values()];
}

/** Extracts `<link rel="modulepreload" ... href="...">` paths from `index.html`. */
export function parseModulePreloads(indexHtml: string): string[] {
  const hrefs: string[] = [];
  for (const tag of indexHtml.matchAll(/<link\b[^>]*>/gi)) {
    const text = tag[0];
    if (!/\brel=["']modulepreload["']/i.test(text)) continue;
    const href = /\bhref=["']([^"']+)["']/i.exec(text)?.[1];
    if (href) hrefs.push(href);
  }
  return hrefs;
}

/** The chunk stems whose closures hold no module of a lazy feature. */
const WITHOUT_LAZY_FEATURES = [...PREAUTH_ENTRIES, 'WorkspaceShellHost', 'Kanban'] as const;
/** The chunk stems whose closures hold only what opens a lazy feature. */
const OPENING_LAZY_FEATURES = ['BoardPage', 'WikiPage', 'FileViewer', 'OrgHost'] as const;

/** The chunk stems whose closures hold no lazy-split module (`LAZY_SPLIT_MODULES`). */
const SPLIT_HOSTS = ['WorkspaceShellHost', 'BoardPage', 'WikiPage', 'FileViewer'] as const;

/**
 * Where a closure holds a string that only lazy code it leaves out names (`lazyStrings`):
 * a lazy feature's, left out of the boot's, a pre-auth entry's, `WorkspaceShellHost`'s,
 * `Kanban`'s and the pages that open features; a lazy-split module's, out of `SPLIT_HOSTS`'.
 */
export function lazyStringLeaks(
  chunks: readonly ChunkGraphNode[],
  byFile: ReadonlyMap<string, ChunkGraphNode>,
  lazy: ReadonlyMap<string, LazyString>,
): string[] {
  const problems: string[] = [];
  if (lazy.size === 0) return problems;
  const isFeature = new Set(LAZY_FEATURES.map(({ directory }) => directory));
  const hosts = [...WITHOUT_LAZY_FEATURES, ...OPENING_LAZY_FEATURES];
  for (const stem of hosts) {
    const roots = chunks.filter((chunk) => chunkStem(chunk.fileName) === stem);
    const splitHost = (SPLIT_HOSTS as readonly string[]).includes(stem);
    for (const reached of staticClosure(roots, byFile)) {
      for (const rawId of reached.moduleIds) {
        const norm = rawId.replaceAll('\\', '/').split('?')[0] ?? '';
        const at = norm.indexOf(MESSAGES);
        const string = at < 0 ? undefined : lazy.get(norm.slice(at));
        if (!string?.units.every((unit) => isFeature.has(unit) || splitHost)) continue;
        problems.push(
          `"${stem}" static closure holds "${norm.slice(at)}", named only by ${string.units.join(', ')}, via "${reached.fileName}"`,
        );
      }
    }
  }
  return problems;
}

/** Where a lazy feature's modules are in a closure they must stay out of (`LAZY_FEATURES`). */
export function lazyFeatureLeaks(chunks: readonly ChunkGraphNode[]): string[] {
  const problems: string[] = [];
  const byFile = new Map(chunks.map((chunk) => [chunk.fileName, chunk]));
  const stems = [...WITHOUT_LAZY_FEATURES, ...OPENING_LAZY_FEATURES];
  for (const stem of stems) {
    const roots = chunks.filter((chunk) => chunkStem(chunk.fileName) === stem);
    const opening = (OPENING_LAZY_FEATURES as readonly string[]).includes(stem);
    for (const reached of staticClosure(roots, byFile)) {
      for (const rawId of reached.moduleIds) {
        const norm = rawId.replaceAll('\\', '/').split('?')[0] ?? '';
        for (const { directory, opens } of LAZY_FEATURES) {
          const at = norm.indexOf(directory);
          if (at < 0) continue;
          const inside = norm.slice(at + directory.length);
          if (opening && opens.includes(inside)) continue;
          problems.push(
            `"${stem}" static closure leaks lazy feature module "${directory}${inside}" via "${reached.fileName}"`,
          );
        }
      }
    }
  }
  problems.push(...keptElsewhereLeaks(chunks, byFile));
  return problems;
}

/**
 * Where a module of a lazy feature kept outside its folder (`elsewhere`) is in a
 * closure it must stay out of: as the folder, and for a pre-auth entry also among
 * the chunks it names to preload for what it imports on demand. A value of the
 * webhooks' state imported by the memory backend lands in no pre-auth closure, but
 * puts its chunk's name in the backend's list, which every entry before sign-in
 * loads.
 */
function keptElsewhereLeaks(
  chunks: readonly ChunkGraphNode[],
  byFile: ReadonlyMap<string, ChunkGraphNode>,
): string[] {
  const problems: string[] = [];
  const kept = LAZY_FEATURES.flatMap((feature) => feature.elsewhere ?? []);
  if (kept.length === 0) return problems;
  for (const stem of [...WITHOUT_LAZY_FEATURES, ...OPENING_LAZY_FEATURES]) {
    const roots = chunks.filter((chunk) => chunkStem(chunk.fileName) === stem);
    const preAuth = (PREAUTH_ENTRIES as readonly string[]).includes(stem);
    const reachedAll = preAuth ? namedClosure(roots, byFile) : staticClosure(roots, byFile);
    for (const reached of reachedAll) {
      for (const rawId of reached.moduleIds) {
        const norm = rawId.replaceAll('\\', '/').split('?')[0] ?? '';
        const module = kept.find((one) => norm.endsWith(one));
        if (module === undefined) continue;
        problems.push(
          `"${stem}" closure leaks lazy feature module "${module}" via "${reached.fileName}"`,
        );
      }
    }
  }
  return problems;
}

/**
 * Where a page a signed-out reader opens past the entry (`SIGNED_OUT_PAGES`) statically
 * reaches a chunk `forbiddenWithoutSession` forbids: a signed-in host, the strings after
 * sign-in, or those only lazy code names.
 * Its chunk is the one that holds its source module; none holding it fails closed.
 */
function signedOutLeaks(
  chunks: readonly ChunkGraphNode[],
  byFile: ReadonlyMap<string, ChunkGraphNode>,
): string[] {
  const problems: string[] = [];
  for (const page of SIGNED_OUT_PAGES) {
    const roots = chunks.filter((chunk) =>
      chunk.moduleIds.some((id) =>
        id.replaceAll('\\', '/').split('?')[0]?.endsWith(`/${page.source}`),
      ),
    );
    if (roots.length === 0) {
      problems.push(`missing the chunk of signed-out page "${page.name}" (${page.source})`);
      continue;
    }
    for (const reached of staticClosure(roots, byFile)) {
      if (forbiddenWithoutSession(chunkStem(reached.fileName))) {
        problems.push(
          `signed-out page "${page.name}" statically imports forbidden chunk "${reached.fileName}"`,
        );
      }
    }
  }
  return problems;
}

/** Verifies chunk cycles, `index.html` preloads, pre-auth closures, and lazy-split boundaries. */
export function verifyChunkIsolation(
  chunks: readonly ChunkGraphNode[],
  indexHtml?: string,
  lazy: ReadonlyMap<string, LazyString> = new Map(),
): string[] {
  const problems: string[] = [];
  const byFile = new Map(chunks.map((chunk) => [chunk.fileName, chunk]));
  const byStem = new Map<string, ChunkGraphNode[]>();
  for (const chunk of chunks) {
    const stem = chunkStem(chunk.fileName);
    const list = byStem.get(stem) ?? [];
    list.push(chunk);
    byStem.set(stem, list);
  }

  for (const scc of findChunkCycles(chunks)) {
    problems.push(`static chunk import cycle: ${scc.join(' <-> ')}`);
  }

  if (indexHtml !== undefined) {
    for (const href of parseModulePreloads(indexHtml)) {
      const stem = chunkStem(href);
      if (!EXPECTED_BOOT_PRELOADS.has(stem)) {
        problems.push(`unexpected modulepreload in index.html: ${href} (stem "${stem}")`);
      }
    }
  }

  for (const entryStem of PREAUTH_ENTRIES) {
    const roots = byStem.get(entryStem) ?? [];
    if (roots.length === 0) {
      problems.push(`missing expected pre-auth chunk stem "${entryStem}"`);
      continue;
    }
    for (const reached of staticClosure(roots, byFile)) {
      const stem = chunkStem(reached.fileName);
      if (forbiddenWithoutSession(stem)) {
        problems.push(
          `pre-auth chunk "${entryStem}" statically imports forbidden chunk "${reached.fileName}"`,
        );
      }
      for (const rawId of reached.moduleIds) {
        const norm = rawId.replaceAll('\\', '/').split('?')[0] ?? '';
        if (FORBIDDEN_PREAUTH_MODULES.some((suffix) => norm.endsWith(suffix))) {
          problems.push(
            `pre-auth chunk "${entryStem}" statically bundles "${norm}" via "${reached.fileName}"`,
          );
        }
      }
    }
  }

  problems.push(...signedOutLeaks(chunks, byFile));
  problems.push(...lazyFeatureLeaks(chunks));

  problems.push(...lazyStringLeaks(chunks, byFile, lazy));

  for (const hostStem of SPLIT_HOSTS) {
    const roots = byStem.get(hostStem) ?? [];
    if (roots.length === 0) {
      problems.push(`missing expected host chunk stem "${hostStem}"`);
      continue;
    }
    for (const reached of staticClosure(roots, byFile)) {
      for (const rawId of reached.moduleIds) {
        const norm = rawId.replaceAll('\\', '/').split('?')[0] ?? '';
        for (const lazySuffix of LAZY_SPLIT_MODULES) {
          if (norm.endsWith(lazySuffix)) {
            problems.push(
              `"${hostStem}" static closure leaks lazy module "${lazySuffix}" via "${reached.fileName}"`,
            );
          }
        }
      }
    }
  }

  return problems;
}

/** Vite build plugin enforcing Tarjan SCC cycle-freeness, boot preload bounds, and lazy-chunk isolation. */
export function checkChunkIsolation(webRoot?: string): Plugin {
  const chunks: ChunkGraphNode[] = [];
  let lazy: Map<string, LazyString> | undefined;
  const lazyOf = (): Map<string, LazyString> =>
    (lazy ??= webRoot ? lazyStrings(webRoot) : new Map<string, LazyString>());
  return {
    name: 'fvoci:check-chunk-isolation',
    apply: 'build',
    generateBundle(_options, bundle) {
      chunks.length = 0;
      for (const item of Object.values(bundle)) {
        if (item.type === 'chunk') {
          chunks.push({
            fileName: item.fileName,
            imports: item.imports,
            moduleIds: item.moduleIds,
            dynamicImports: item.dynamicImports,
          });
        }
      }
      const problems = verifyChunkIsolation(chunks, undefined, lazyOf());
      if (problems.length > 0) {
        chunks.length = 0;
        this.error(`chunk isolation check failed:\n  ${problems.join('\n  ')}`);
      }
    },
    async closeBundle(error?: Error) {
      if (error || chunks.length === 0) return;
      const { root, build } = this.environment.config;
      const htmlPath = path.join(path.resolve(root, build.outDir), 'index.html');
      let indexHtml: string;
      try {
        indexHtml = await readFile(htmlPath, 'utf8');
      } catch (readError) {
        const message = readError instanceof Error ? readError.message : String(readError);
        this.error(
          `chunk isolation check failed: could not read ${htmlPath} to verify modulepreload entries (${message})`,
        );
      }
      const problems = verifyChunkIsolation(chunks, indexHtml, lazyOf());
      if (problems.length > 0) {
        this.error(`chunk isolation check failed:\n  ${problems.join('\n  ')}`);
      }
    },
  };
}
