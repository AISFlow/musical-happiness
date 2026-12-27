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

/** The keys `letter` cites, each once, in the order they are met. */
function keysOf({ meta, groups }: Letter): string[] {
  const texts = groups.flatMap(({ items }) =>
    items.flatMap(({ comment, response, changes }) => [comment, response, changes]),
  );
  const found = [meta.opening, ...texts]
    .flatMap(paragraphsOf)
    .flatMap(findCitations)
    .flatMap(({ items }) => items.map(({ key }) => key));
  return [...new Set(found)];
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
    for (const { key, item } of citations) if (item) references.set(key, apaReference(item));
  }
  return { references, unknown: keys.filter((key) => !references.has(key)) };
}
