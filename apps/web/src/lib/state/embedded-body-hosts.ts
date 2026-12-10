/**
 * Collects the four workspace-scoped embedded body hosts (`boardViews`,
 * `transclusions`, `syncedBlocks`, `actionButtons`) for non-diary documents
 * (wiki pages, board cards, course units) in one place.
 */
import type { ActionButtonHost } from '../editor/action-button-read.ts';
import type { BoardViewHost } from '../editor/board-view-read.ts';
import type { SyncedBlockHost } from '../editor/synced-block-read.ts';
import type { TransclusionHost } from '../editor/transclusion-read.ts';

import { embeddedActionButtons } from './embedded-action-buttons.svelte.ts';
import { embeddedBoards } from './embedded-board.svelte.ts';
import { embeddedSyncedBlocks } from './embedded-synced-blocks.svelte.ts';
import { embeddedTransclusions } from './embedded-transclusions.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

export interface EmbeddedBodyHosts {
  readonly boardViews: BoardViewHost | undefined;
  readonly transclusions: TransclusionHost | undefined;
  readonly syncedBlocks: SyncedBlockHost | undefined;
  readonly actionButtons: ActionButtonHost | undefined;
}

/** Returns all workspace-level embedded body hosts for a page, card, or unit (never a diary). */
export function embeddedBodyHosts(
  workspace: Workspace,
  containerId: string,
  blockId: string,
): EmbeddedBodyHosts {
  return {
    boardViews: embeddedBoards(workspace).host,
    transclusions: embeddedTransclusions(workspace).hostFor(blockId),
    syncedBlocks: embeddedSyncedBlocks(workspace).hostFor(containerId, blockId),
    actionButtons: embeddedActionButtons(workspace).host,
  };
}
