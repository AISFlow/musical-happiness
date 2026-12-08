/**
 * What draws and manages bi-directional synced blocks inside the workspace's
 * bodies (`synced-block.ts`, `SyncedBlockHost.svelte`): set while the
 * workspace's pane is shown, and read by wiki pages, board cards, and course
 * units through `hostFor(containerId, blockId)` — never by diaries or comments.
 */
import type { DocNode } from '../editor/schema.ts';
import type { SyncedBlockDetachContext, SyncedBlockHost } from '../editor/synced-block-read.ts';

import type { Workspace } from './workspace.svelte.ts';

/** App-provided synced block mounting and persistence hooks. */
export interface SyncedBlockDrawing {
  readonly workspaceId: string | undefined;
  mount(
    place: HTMLElement,
    syncedBlockId: string,
    containerId: string,
    blockId: string,
    context: SyncedBlockDetachContext,
  ): () => void;
  createSyncedBlock(
    containerId: string,
    blockId: string,
    initialBody?: DocNode,
  ): Promise<string | undefined>;
  attachUsage(syncedBlockId: string, containerId: string, blockId: string): Promise<void>;
  detachUsage(syncedBlockId: string, blockId: string): Promise<void>;
}

export class EmbeddedSyncedBlocks {
  drawing = $state.raw<SyncedBlockDrawing | undefined>(undefined);

  /** Returns the `SyncedBlockHost` bound to `containerId` and `blockId`, or undefined before mount. */
  hostFor(containerId: string, blockId: string): SyncedBlockHost | undefined {
    const drawing = this.drawing;
    if (!drawing) return undefined;
    return {
      workspaceId: drawing.workspaceId,
      mount: (place, syncedBlockId, context) =>
        drawing.mount(place, syncedBlockId, containerId, blockId, context),
      createSyncedBlock: (initialBody) =>
        drawing.createSyncedBlock(containerId, blockId, initialBody),
      attachUsage: (syncedBlockId) => drawing.attachUsage(syncedBlockId, containerId, blockId),
      detachUsage: (syncedBlockId) => drawing.detachUsage(syncedBlockId, blockId),
    };
  }
}

const byWorkspace = new WeakMap<Workspace, EmbeddedSyncedBlocks>();

/** The embedded synced-block host registry for `workspace`. */
export function embeddedSyncedBlocks(workspace: Workspace): EmbeddedSyncedBlocks {
  let held = byWorkspace.get(workspace);
  if (!held) {
    held = new EmbeddedSyncedBlocks();
    byWorkspace.set(workspace, held);
  }
  return held;
}
