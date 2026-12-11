/**
 * The pages a link opens before a session, as the build's tests draw them into a graph
 * of chunks or a bundle.
 */
import path from 'node:path';

import { PREAUTH_ENTRIES, type ChunkGraphNode } from '../../tools/build/chunk-isolation.ts';

/** The pre-auth pages a link opens (mail, a form's, a site's), each a chunk of its own: those of `PREAUTH_ENTRIES` from the first on. */
const LINK_PAGES = PREAUTH_ENTRIES.slice(PREAUTH_ENTRIES.indexOf('ResetPasswordApp'));

/** Those pages as chunks of a graph, numbered from `first` on. */
export function linkPageChunks(first: number): ChunkGraphNode[] {
  return LINK_PAGES.map((stem, at) => ({
    fileName: `static/${stem}-${(first + at).toString(16).padStart(16, '0')}.js`,
    imports: [],
    moduleIds: [`/repo/apps/web/src/app/${stem}.svelte`],
  }));
}

/** Those pages as chunks of a bundle Rolldown hands the plugin. */
export const linkPageBundle = (first: number): Record<string, ChunkGraphNode & { type: 'chunk' }> =>
  Object.fromEntries(
    linkPageChunks(first).map((chunk) => [chunk.fileName, { type: 'chunk' as const, ...chunk }]),
  );

export const WEB_ROOT = path.resolve(import.meta.dirname, '../..');
