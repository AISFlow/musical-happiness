/**
 * Where a quote of a paper can be put: a page of a wiki of the workspace shown, or an item
 * of one of its R&R boards. Of the containers only those two kinds are ever offered, asked
 * for or written, by what they are and not by what they are not: a diary is neither.
 */
import { compareCodes, isRnrBoard, rnrProperties } from '$lib/logic/rnr-schema.ts';
import type { Container } from '$lib/logic/wire.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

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

/** What of `container` a quote can be put in: its pages, the last changed first, or its items by code. */
export async function targetsIn(
  workspace: Workspace,
  container: Container,
  kind: TargetKind,
): Promise<QuoteTarget[]> {
  if (!holds(workspace, container, kind)) return [];
  const { backend } = workspace;
  if (kind === 'page') {
    const pages = (await backend.wiki?.pages(container.id)) ?? [];
    return pages
      .toSorted((first, second) => second.updatedAt - first.updatedAt)
      .map(({ id, title }) => ({ id, label: title }));
  }
  const code = rnrProperties(container.cardProperties).code?.id ?? '';
  const items = (await backend.cards(container.id)).flatMap(({ id, title, fields }) => {
    const value = fields.properties[code];
    return typeof value === 'string' && value.trim() !== '' && !fields.isTemplate
      ? [{ id, title, code: value.trim() }]
      : [];
  });
  return items
    .toSorted((first, second) => compareCodes(first.code, second.code))
    .map((item) => ({ id: item.id, label: `${item.code} — ${item.title}` }));
}
