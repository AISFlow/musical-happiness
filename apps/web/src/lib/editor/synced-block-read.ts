/**
 * The place of a bi-directional synced block where a body is only read
 * (`render.ts`, `BodyView.svelte`), and the host interface the app passes in
 * to mount live synced content into it. Imports nothing of TipTap or Svelte
 * so the read-only body view stays light.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import { isBlockId, type DocNode } from './schema-rules.ts';
import type { RoomView } from './transclusion-read.ts';

export const SYNCED_BLOCK_ATTRIBUTE = 'data-synced-block';
export const SYNCED_BLOCK_ID_ATTRIBUTE = 'data-synced-block-id';

/** Callbacks supplied by the active editor when a synced block is detached into local content. */
export interface SyncedBlockDetachContext {
  readonly editable: boolean;
  /** Given in a talk, where the block is drawn as the room sees it. */
  readonly roomView?: RoomView | undefined;
  detach?: (localBody: DocNode) => void;
}

/** Mounts a synced block into `place`, returning a cleanup callback. */
export type MountSyncedBlock = (
  place: HTMLElement,
  syncedBlockId: string,
  context: SyncedBlockDetachContext,
) => () => void;

/**
 * What the app provides to a body that may display or create synced blocks.
 * Which blocks embed a synced block is not told here: the server reads it from
 * every body it stores.
 */
export interface SyncedBlockHost {
  mount: MountSyncedBlock;
  /** Creates a new synced block owned by the current container. */
  createSyncedBlock?: (initialBody?: DocNode) => Promise<string | undefined>;
  /** Workspace identifier for parsing pasted synced-block links. */
  workspaceId?: string;
}

/** Validates a synced block identifier attribute, or returns undefined if empty/invalid. */
export function syncedBlockTargetOf(id: unknown): string | undefined {
  return typeof id === 'string' && isBlockId(id) ? id : undefined;
}

/** Renders the uniform unavailable placeholder when the synced block cannot be seen. */
function drawUnseen(place: HTMLElement): () => void {
  const said = place.ownerDocument.createElement('p');
  said.className = 'my-1 rounded-lg border px-4 py-3 text-sm text-muted-foreground';
  said.setAttribute('data-synced-block-state', 'unseen');
  said.textContent = m.editor_synced_block_unseen();
  place.replaceChildren(said);
  return () => {
    said.remove();
  };
}

/** Mounts synced block content into `place`, or renders the uniform unseen placeholder. */
export function drawSyncedBlock(
  place: HTMLElement,
  syncedBlockId: string | undefined,
  mount: MountSyncedBlock | undefined,
  context: SyncedBlockDetachContext = { editable: false },
): () => void {
  return syncedBlockId && mount ? mount(place, syncedBlockId, context) : drawUnseen(place);
}

/**
 * Mounts every synced block placeholder inside a rendered read-only body
 * (`BodyView.svelte`). `_placed` are what was placed in `root`, so that an
 * attachment draws again when they change.
 */
export function mountSyncedBlocks(
  root: HTMLElement,
  mount: MountSyncedBlock | undefined,
  ..._placed: unknown[]
): () => void {
  const stops = [...root.querySelectorAll<HTMLElement>(`div[${SYNCED_BLOCK_ATTRIBUTE}]`)]
    .filter((place) => {
      const outer = place.parentElement?.closest(`[${SYNCED_BLOCK_ATTRIBUTE}]`);
      return !outer || !root.contains(outer);
    })
    .map((place) =>
      drawSyncedBlock(
        place,
        syncedBlockTargetOf(place.getAttribute(SYNCED_BLOCK_ID_ATTRIBUTE)),
        mount,
      ),
    );
  return () => {
    for (const stop of stops) stop();
  };
}

/** Builds the DOM frame of a synced block for read-only rendering (`render.ts`). */
export function drawSyncedBlockPlace(page: Document, id: unknown): HTMLElement {
  const place = page.createElement('div');
  place.className = 'doc-synced-block';
  place.setAttribute(SYNCED_BLOCK_ATTRIBUTE, '');
  place.setAttribute(SYNCED_BLOCK_ID_ATTRIBUTE, typeof id === 'string' ? id : '');
  return place;
}
