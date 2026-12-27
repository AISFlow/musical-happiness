/**
 * The papers a letter cites (`[@kim2026attention]`), as references of the workspace's
 * library: which paper a key names is the server's to say, for the reader.
 */
import { findCitations } from '$lib/editor/citations.ts';
import { apaReference } from '$lib/logic/citation-export.ts';
import type { Backend } from '$lib/state/backend.ts';

import type { References } from './export/html.ts';
import { paragraphsOf, type Letter } from './export/letter.ts';

/** The most keys the server is asked about at once. */
const KEYS_AT_ONCE = 50;

/**
 * The keys `letter` cites in the order they are met, each once in any case, as first written:
 * the server compares them without case, and answers each once.
 */
function keysOf({ meta, groups }: Letter): string[] {
  const texts = groups.flatMap(({ items }) =>
    items.flatMap(({ comment, response, changes }) => [comment, response, changes]),
  );
  const found = new Map<string, string>();
  for (const { items } of [meta.opening, ...texts].flatMap(paragraphsOf).flatMap(findCitations)) {
    for (const { key } of items) {
      if (!found.has(key.toLowerCase())) found.set(key.toLowerCase(), key);
    }
  }
  return [...found.values()];
}

export interface CitedReferences {
  readonly references: References;
  /** The keys that name no paper the reader has. */
  readonly unknown: readonly string[];
}

/** The references of the papers `letter` cites. Fails when the library cannot be asked. */
export async function referencesOf(
  letter: Letter,
  backend: Pick<Backend, 'library'>,
  workspaceId: string,
  signal: AbortSignal,
): Promise<CitedReferences> {
  const keys = keysOf(letter);
  const references = new Map<string, string>();
  const library = keys.length > 0 ? await backend.library?.() : undefined;
  for (let at = 0; library && at < keys.length; at += KEYS_AT_ONCE) {
    const asked = keys.slice(at, at + KEYS_AT_ONCE);
    const { citations } = await library.resolveCitekeys(workspaceId, asked, signal);
    for (const { key, item } of citations) {
      if (!item) continue;
      // Papers are told apart by their references: one without a title is named by its file.
      const reference = apaReference({ ...item, title: item.title || item.fileName });
      references.set(key.toLowerCase(), reference);
    }
  }
  return { references, unknown: keys.filter((key) => !references.has(key.toLowerCase())) };
}
