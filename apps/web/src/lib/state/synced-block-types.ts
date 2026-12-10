/**
 * Types for workspace-scoped Synced Blocks (`/동기화 블록`) exposed through
 * `Backend.syncedBlocks` (`backend.ts`). Which blocks embed one (`usages`) the
 * server reads from the bodies it stores: no call here says it.
 *
 * Pure TypeScript types (0 B emitted at runtime).
 */
import type { DocNode } from '../editor/schema.ts';
import type { Block, ContainerKind } from '../logic/wire.ts';

/** A host block (wiki page, board card, or course unit) whose body embeds a synced block. */
export interface SyncedBlockUsage {
  readonly containerId: string;
  readonly containerKind: ContainerKind;
  readonly containerTitle: string;
  readonly blockId: string;
  readonly blockType: Block['type'];
  readonly blockTitle: string;
  readonly updatedAt: number;
}

/** A bi-directional synced block returned to an authorized reader. */
export interface SyncedBlockView {
  readonly id: string;
  readonly workspaceId: string;
  readonly sourceContainerId: string;
  readonly title: string;
  /** `null` for an empty synced block. */
  readonly bodyJson: DocNode | null;
  readonly version: number;
  readonly canEdit: boolean;
  readonly createdBy: string;
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly usages: readonly SyncedBlockUsage[];
}

/** Payload for creating a new workspace-scoped synced block. */
export interface CreateSyncedBlockInput {
  readonly sourceContainerId: string;
  readonly title?: string | undefined;
  /** Left out, `null` or an empty document: an empty synced block. */
  readonly bodyJson?: DocNode | null | undefined;
}

/** Payload for updating a synced block with optimistic concurrency (`expectedVersion`). */
export interface UpdateSyncedBlockInput {
  readonly expectedVersion: number;
  readonly title?: string | undefined;
  /** Left out keeps the body; `null` or an empty document empties it. */
  readonly bodyJson?: DocNode | null | undefined;
}

/** Workspace-scoped bi-directional Synced Block API. */
export interface SyncedBlocks {
  create(workspaceId: string, input: CreateSyncedBlockInput): Promise<SyncedBlockView>;
  get(workspaceId: string, syncedBlockId: string): Promise<SyncedBlockView>;
  /**
   * Saves a synced block's body. `account`: sent again by the view that kept it when
   * the server did not read it, as the account it was written under; refused under
   * another.
   */
  update(
    workspaceId: string,
    syncedBlockId: string,
    input: UpdateSyncedBlockInput,
    account?: string,
  ): Promise<SyncedBlockView>;
  remove(workspaceId: string, syncedBlockId: string): Promise<void>;
}

/** Optional lazy synced-blocks capability of a `Backend` (absent on public shared links). */
export interface SyncedBlocksOfBackend {
  readonly syncedBlocks?: () => Promise<SyncedBlocks>;
}
