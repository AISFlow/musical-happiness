/**
 * The pages a link opens before a session, and those a signed-out reader opens past
 * them, as the build's tests draw them into a graph of chunks or a bundle.
 */
import path from 'node:path';

import {
  PREAUTH_ENTRIES,
  SESSIONLESS_PAGES,
  type ChunkGraphNode,
} from '../../tools/build/chunk-isolation.ts';

/**
 * The pre-auth pages a link opens (mail, a form's, a site's), each a chunk of its own: those
 * of `PREAUTH_ENTRIES` from the first on, then the pages a signed-out reader opens past them.
 */
const LINK_PAGES = SESSIONLESS_PAGES.slice(PREAUTH_ENTRIES.indexOf('ResetPasswordApp'));

/** Those pages as chunks of a graph, numbered from `first` on. */
export function linkPageChunks(first: number): ChunkGraphNode[] {
  return LINK_PAGES.map(({ name, source }, at) => ({
    fileName: `static/${name}-${(first + at).toString(16).padStart(16, '0')}.js`,
    imports: [],
    moduleIds: [`/repo/apps/web/${source}`],
  }));
}

/** Those pages as chunks of a bundle Rolldown hands the plugin. */
export const linkPageBundle = (first: number): Record<string, ChunkGraphNode & { type: 'chunk' }> =>
  Object.fromEntries(
    linkPageChunks(first).map((chunk) => [chunk.fileName, { type: 'chunk' as const, ...chunk }]),
  );

export const WEB_ROOT = path.resolve(import.meta.dirname, '../..');
