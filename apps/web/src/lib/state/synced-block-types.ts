/**
 * Types for workspace-scoped bi-directional Synced Blocks (`/동기화 블록`)
 * exposed through `Backend.syncedBlocks` (`backend.ts`).
 *
 * Pure TypeScript types (0 B emitted at runtime).
 */
import type { DocNode } from '../editor/schema.ts';
import type { Block, ContainerKind } from '../logic/wire.ts';

/** A host block (wiki page, board card, or course unit) embedding a synced block. */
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
  readonly bodyJson: DocNode | null;
  readonly bodyMarkdown: string;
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
  readonly blockId?: string | undefined;
  readonly title?: string | undefined;
  readonly bodyJson: DocNode;
  readonly bodyMarkdown?: string | undefined;
}

/** Payload for updating a synced block with optimistic concurrency (`expectedVersion`). */
export interface UpdateSyncedBlockInput {
  readonly expectedVersion: number;
  readonly title?: string | undefined;
  readonly bodyJson: DocNode;
  readonly bodyMarkdown?: string | undefined;
}

/** Workspace-scoped bi-directional Synced Block API. */
export interface SyncedBlocks {
  create(workspaceId: string, input: CreateSyncedBlockInput): Promise<SyncedBlockView>;
  get(workspaceId: string, syncedBlockId: string): Promise<SyncedBlockView>;
  update(
    workspaceId: string,
    syncedBlockId: string,
    input: UpdateSyncedBlockInput,
  ): Promise<SyncedBlockView>;
  remove(workspaceId: string, syncedBlockId: string): Promise<void>;
  attachUsage(
    workspaceId: string,
    syncedBlockId: string,
    containerId: string,
    blockId: string,
  ): Promise<void>;
  detachUsage(workspaceId: string, syncedBlockId: string, blockId: string): Promise<void>;
}

/** Optional lazy synced-blocks capability of a `Backend` (absent on public shared links). */
export interface SyncedBlocksOfBackend {
  readonly syncedBlocks?: () => Promise<SyncedBlocks>;
}
