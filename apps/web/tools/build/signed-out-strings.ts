/**
 * The strings of the pages read without a session, placed by the pages whose own modules
 * name them.
 *
 * Rolldown's graph says which modules load with a page: its static closure. The message
 * keys those modules name (`messageReferences`, as the key check reads them) are the
 * page's strings. Each message module a signed-out reader's page (`SIGNED_OUT_PAGES`)
 * names goes in the chunk of the set of those pages that name it, so such a page loads the
 * strings its own modules name, no other page's, and none of the strings after sign-in
 * (`signedOutStrings`). Those the signed-in shell (`SHELL_PAGE`) names as well, untitled
 * names and references, go in one chunk of their own: the shell loads it, and no reader's
 * set. A group of strings loaded before a session keeps those that a page without one
 * (`SESSIONLESS_PAGES`) names (`namedBy`). A message left (`null`) goes to the groups after.
 */
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import path from 'node:path';

import type { Rolldown } from 'vite';

import { messageReferences } from '../i18n/keys.ts';
import {
  SESSIONLESS_PAGES,
  SIGNED_OUT_PAGES,
  type SignedOutPage,
} from './chunk-isolation-rules.ts';

/** What paraglide writes, and the module that exports every message, each from a module of its own. */
const GENERATED = 'src/lib/i18n/paraglide/';
const MESSAGE_INDEX = 'src/lib/i18n/paraglide/messages/_index.js';

/** The source files whose text names messages. */
const SOURCE_FILE = /\.(?:svelte|ts|js)$/;

export interface SignedOutStrings {
  /** The chunk of each message module that some page names: `i18n-open-` and its set of pages. */
  readonly chunkOf: ReadonlyMap<string, string>;
  /** Each page's strings: every key its modules name, with a module that names it. */
  readonly keysOf: ReadonlyMap<string, ReadonlyMap<string, string>>;
}

/** The source modules of `root`'s static closure, by id: what loads with it. */
function staticSources(root: string, webRoot: string, ctx: Rolldown.ChunkingContext): string[] {
  const sources = path.join(webRoot, 'src') + path.sep;
  const generated = path.join(webRoot, GENERATED);
  const seen = new Set<string>();
  const queue = [root];
  while (queue.length > 0) {
    const id = queue.pop() ?? '';
    if (seen.has(id)) continue;
    seen.add(id);
    for (const next of ctx.getModuleInfo(id)?.importedIds ?? []) {
      const file = next.split('?')[0] ?? '';
      if (file.startsWith(sources) && !file.startsWith(generated)) queue.push(next);
    }
  }
  return [...seen];
}

/** The keys a source module names, read once from its file. */
function keysNamedBy(id: string, read: Map<string, readonly string[]>): readonly string[] {
  const file = id.split('?')[0] ?? '';
  if (!SOURCE_FILE.test(file)) return [];
  let keys = read.get(file);
  if (!keys) {
    keys = messageReferences(readFileSync(file, 'utf8'));
    read.set(file, keys);
  }
  return keys;
}

/** The signed-in shell, by its source module: every page after sign-in loads its closure. */
export const SHELL_PAGE: SignedOutPage = {
  name: 'WorkspaceShellHost',
  source: 'src/app/WorkspaceShellHost.svelte',
};

/** `i18n-open-` and six hex digits of the set of pages: the same set, the same name. */
function chunkName(pages: readonly string[]): string {
  const digest = createHash('sha256').update(pages.join('\n')).digest('hex');
  return `i18n-open-${digest.slice(0, 6)}`;
}

/** Each page's strings: every key its modules name, with a module that names it. Throws when a page is not in the graph. */
function pageStrings(
  webRoot: string,
  ctx: Rolldown.ChunkingContext,
  pages: readonly SignedOutPage[],
): Map<string, Map<string, string>> {
  const read = new Map<string, readonly string[]>();
  const keysOf = new Map<string, Map<string, string>>();
  for (const page of pages) {
    const root = path.join(webRoot, page.source);
    if (!ctx.getModuleInfo(root)) {
      throw new Error(`signed-out strings: no module ${page.source} for page "${page.name}"`);
    }
    const keys = new Map<string, string>();
    for (const id of staticSources(root, webRoot, ctx)) {
      for (const key of keysNamedBy(id, read)) if (!keys.has(key)) keys.set(key, id);
    }
    keysOf.set(page.name, keys);
  }
  return keysOf;
}

/** Each message module with the keys it exports. Throws when the messages are not in the graph. */
function messageModules(
  webRoot: string,
  ctx: Rolldown.ChunkingContext,
): [string, readonly string[]][] {
  const index = ctx.getModuleInfo(path.join(webRoot, MESSAGE_INDEX));
  if (!index) throw new Error(`signed-out strings: no module ${MESSAGE_INDEX}`);
  return index.importedIds.map((message) => [message, ctx.getModuleInfo(message)?.exports ?? []]);
}

/**
 * Where each message module that a signed-out page names goes: the chunk of the set of pages
 * that name it, or the shell's own (`shell`, none for `null`) when the shell names it too.
 * Throws when a page or the messages are not in the graph.
 */
export function placeSignedOutStrings(
  webRoot: string,
  ctx: Rolldown.ChunkingContext,
  pages: readonly SignedOutPage[] = SIGNED_OUT_PAGES,
  shell: SignedOutPage | null = SHELL_PAGE,
): SignedOutStrings {
  const keysOf = pageStrings(webRoot, ctx, shell ? [...pages, shell] : pages);
  const shellKeys = shell ? keysOf.get(shell.name) : undefined;
  const chunkOf = new Map<string, string>();
  for (const [message, exported] of messageModules(webRoot, ctx)) {
    const naming = pages
      .filter((page) => exported.some((key) => keysOf.get(page.name)?.has(key)))
      .map((page) => page.name);
    if (naming.length === 0) continue;
    const shared = shell && exported.some((key) => shellKeys?.has(key));
    chunkOf.set(message, chunkName(shared ? [shell.name] : naming));
  }
  return { chunkOf, keysOf };
}

/** A group's `name`, from what `place` finds once in each build's graph. */
function perBuild(
  place: (ctx: Rolldown.ChunkingContext) => ReadonlyMap<string, string>,
): Rolldown.CodeSplittingNameFunction {
  const placed = new WeakMap<Rolldown.ChunkingContext, ReadonlyMap<string, string>>();
  return (moduleId, ctx) => {
    let chunkOf = placed.get(ctx);
    if (!chunkOf) {
      chunkOf = place(ctx);
      placed.set(ctx, chunkOf);
    }
    return chunkOf.get(moduleId) ?? null;
  };
}

/**
 * The `name` of a group of messages that holds those a signed-out page names, in chunks by
 * the set of pages that name them, and leaves the rest (`null`) to the groups after it.
 */
export function signedOutStrings(
  webRoot: string,
  pages: readonly SignedOutPage[] = SIGNED_OUT_PAGES,
  shell: SignedOutPage | null = SHELL_PAGE,
): Rolldown.CodeSplittingNameFunction {
  return perBuild((ctx) => placeSignedOutStrings(webRoot, ctx, pages, shell).chunkOf);
}

/**
 * The `name` of a group, `name`, that keeps the messages one of `pages` names, and leaves
 * the rest (`null`) to the groups after it: what no such page names loads with what does.
 */
export function namedBy(
  webRoot: string,
  name: string,
  pages: readonly SignedOutPage[] = SESSIONLESS_PAGES,
): Rolldown.CodeSplittingNameFunction {
  return perBuild((ctx) => {
    const keysOf = [...pageStrings(webRoot, ctx, pages).values()];
    const kept = new Map<string, string>();
    for (const [message, exported] of messageModules(webRoot, ctx)) {
      if (exported.some((key) => keysOf.some((keys) => keys.has(key)))) kept.set(message, name);
    }
    return kept;
  });
}
