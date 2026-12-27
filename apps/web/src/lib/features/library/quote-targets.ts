/**
 * Where a quote of a paper can be put: a page of a wiki of the workspace shown, or an item
 * of one of its R&R boards. Of the containers only those two kinds are ever offered, asked
 * for or written, by what they are and not by what they are not: a diary is neither.
 */
import { apaReference, citationOf } from '$lib/logic/citation-export.ts';
import { citekeyOf, hasCitekey } from '$lib/logic/citation-export-key.ts';
import {
  codeOf,
  compareCodes,
  isRnrBoard,
  isRnrItem,
  rnrProperties,
} from '$lib/logic/rnr-schema.ts';
import type { Container } from '$lib/logic/wire.ts';
import type { LibraryItemView } from '$lib/state/library-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { paperKey } from './library-filter.ts';

export type TargetKind = 'page' | 'response';

/** A page, or an R&R item, as it is chosen. */
export interface QuoteTarget {
  readonly id: string;
  readonly label: string;
}

/** Whether `container`, one of `workspace`'s, holds what a quote of `kind` is put in. */
function holds(workspace: Workspace, container: Container, kind: TargetKind): boolean {
  if (container.workspaceId !== workspace.info?.id) return false;
  if (container.isTemplate || container.deletedAt) return false;
  return kind === 'page'
    ? container.kind === 'wiki'
    : container.kind === 'board' && isRnrBoard(container.cardProperties);
}

export const targetContainers = (workspace: Workspace, kind: TargetKind): Container[] =>
  workspace.containers.filter((container) => holds(workspace, container, kind));

/** Whether the reader writes in the container: now, or once they join it (`join`). */
export async function writesIn(
  workspace: Workspace,
  containerId: string,
): Promise<'yes' | 'join' | 'no'> {
  const may = await workspace.backend.myPermissions(containerId);
  if (may.canEdit) return 'yes';
  return may.joinPermissions?.canEdit ? 'join' : 'no';
}

/**
 * How a quote put in `workspace` tells its source: by the citation of `paper`, where the
 * paper's key names it there and no other; else by its reference written out. A key of
 * another's shared paper goes before the reader's own, and one made of the paper may be
 * anybody's: cited by either, the quote would be told to be of a paper it is not of.
 */
export async function sourceIn(
  workspace: Workspace,
  paper: LibraryItemView,
  signal: AbortSignal,
): Promise<string> {
  const reference = `— ${apaReference({ ...paper, title: paper.title || paper.fileName })}`;
  if (!hasCitekey(paper)) return reference;
  const spaceId = workspace.info?.id ?? '';
  try {
    const library = await workspace.backend.library?.();
    const answer = await library?.resolveCitekeys(spaceId, [citekeyOf(paper)], signal);
    const named = answer?.citations[0]?.item;
    return named && paperKey(named) === paperKey(paper) ? citationOf(paper) : reference;
  } catch {
    // dropped: not known to be the paper's, the key is not written; the reference is no less true
    return reference;
  }
}

/** What of `container` a quote can be put in: its pages, the last changed first, or its items by code. */
export async function targetsIn(
  workspace: Workspace,
  container: Container,
  kind: TargetKind,
  signal?: AbortSignal,
): Promise<QuoteTarget[]> {
  if (!holds(workspace, container, kind)) return [];
  const { backend } = workspace;
  if (kind === 'page') {
    const pages = (await backend.wiki?.pages(container.id)) ?? [];
    return pages
      .toSorted((first, second) => second.updatedAt - first.updatedAt)
      .map(({ id, title }) => ({ id, label: title }));
  }
  const found = rnrProperties(container.cardProperties);
  return (await backend.cards(container.id, signal ? { signal } : {}))
    .filter((card) => isRnrItem(card, found))
    .map((card) => ({ id: card.id, title: card.title, code: codeOf(card, found) }))
    .sort((first, second) => compareCodes(first.code, second.code))
    .map(({ id, title, code }) => ({ id, label: code ? `${code} — ${title}` : title }));
}
