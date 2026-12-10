/**
 * In-memory implementation of workspace-scoped Synced Blocks, refusing what the
 * Rust server refuses (`crates/server/src/app/synced_blocks.rs`): its
 * permissions, Diary isolation (404, as for nothing), no nesting, optimistic
 * concurrency (`409 version_conflict`), the cap of a workspace and the share
 * of one member in it, removal of an unused one by its maker or a workspace
 * admin, and live broadcast. As on the server, which blocks embed one (`usages`) is read from
 * the bodies of the world's blocks, those in the trash left out, and an empty
 * body is `null`.
 */
import { isEmptyDoc, validateDoc, type DocNode } from '../../editor/schema.ts';
import { SYNCED_BLOCK } from '../../editor/synced-block.ts';
import type {
  CreateSyncedBlockInput,
  SyncedBlocks,
  SyncedBlockUsage,
  SyncedBlockView,
  UpdateSyncedBlockInput,
} from '../synced-block-types.ts';

import { memoryPermissionsOf, reads } from './container-access.ts';
import { fail } from './refuse.ts';
import { copy } from './shapes.ts';
import { workspacesOf } from './spaces.ts';
import type { StoredBlock, World } from './world.ts';

const MAX_SYNCED_BLOCKS_PER_WORKSPACE = 200;
/** How many of them one member makes (`SYNCED_BLOCKS_PER_CREATOR`). */
const MAX_SYNCED_BLOCKS_PER_CREATOR = 50;
const MAX_USAGES_LISTED = 200;
const MAX_TITLE_CHARS = 120;
/** How long one that no body embeds keeps its place in the cap (the server's hour). */
const UNUSED_GRACE_MS = 60 * 60 * 1000;

/** A synced block record held inside `World.syncedBlocks`. */
export interface StoredSyncedBlock {
  id: string;
  workspaceId: string;
  sourceContainerId: string;
  title: string;
  bodyJson: DocNode | null;
  version: number;
  createdBy: string;
  createdAt: number;
  updatedAt: number;
}

function embeds(node: DocNode | null | undefined, syncedBlockId?: string): boolean {
  if (!node) return false;
  if (node.type === SYNCED_BLOCK) {
    return syncedBlockId === undefined || node.attrs?.id === syncedBlockId;
  }
  if (!Array.isArray(node.content)) return false;
  return node.content.some((child) => embeds(child, syncedBlockId));
}

/** The body a client sent as the server reads it: `null` and an empty document are none. */
function storedBody(body: DocNode | null): DocNode | null {
  if (body === null || isEmptyDoc(body)) return null;
  if (validateDoc(body).length > 0) fail(400, 'invalid synced block body');
  if (embeds(body)) {
    fail(400, 'synced blocks cannot contain nested synced blocks', {
      reason: 'nested_synced_block',
    });
  }
  return copy(body);
}

function checkTitle(title: string): void {
  if (Array.from(title).length > MAX_TITLE_CHARS) fail(400, 'title too long');
}

function canEditContainer(world: World, userId: string, containerId: string): boolean {
  const container = world.containers.get(containerId);
  if (!container) return false;
  if (!reads(world, userId, containerId)) return false;
  return memoryPermissionsOf(world, userId, containerId).canEdit;
}

export class MemorySyncedBlocks implements SyncedBlocks {
  readonly #world: World;
  readonly #userId: string;
  readonly #gate: () => Promise<void>;

  constructor(world: World, userId: string, gate: () => Promise<void>) {
    this.#world = world;
    this.#userId = userId;
    this.#gate = gate;
  }

  #assertWorkspace(workspaceId: string): void {
    const member = workspacesOf(this.#world, this.#userId).some((ws) => ws.id === workspaceId);
    if (!member) fail(404, 'workspace not found');
  }

  /** The blocks of its workspace, no diary's, whose bodies embed `record`. */
  #embedders(record: StoredSyncedBlock): StoredBlock[] {
    return [...this.#world.blocks.values()].filter((block) => {
      const container = this.#world.containers.get(block.containerId);
      return (
        container?.workspaceId === record.workspaceId &&
        container.kind !== 'diary' &&
        embeds(block.body, record.id)
      );
    });
  }

  #viewOf(record: StoredSyncedBlock): SyncedBlockView {
    const usages: SyncedBlockUsage[] = [];
    for (const block of this.#embedders(record)) {
      const container = this.#world.containers.get(block.containerId);
      if (!container || !reads(this.#world, this.#userId, container.id)) continue;
      usages.push({
        containerId: container.id,
        containerKind: container.kind,
        containerTitle: container.title,
        blockId: block.id,
        blockType: block.type,
        blockTitle: block.title,
        updatedAt: block.updatedAt,
      });
    }
    return {
      id: record.id,
      workspaceId: record.workspaceId,
      sourceContainerId: record.sourceContainerId,
      title: record.title,
      bodyJson: record.bodyJson === null ? null : copy(record.bodyJson),
      version: record.version,
      canEdit: canEditContainer(this.#world, this.#userId, record.sourceContainerId),
      createdBy: record.createdBy,
      createdAt: record.createdAt,
      updatedAt: record.updatedAt,
      usages: usages.slice(0, MAX_USAGES_LISTED),
    };
  }

  /** Whether no body embeds `record`, of a block or of one in the trash. */
  #unused(record: StoredSyncedBlock): boolean {
    if (this.#embedders(record).length > 0) return false;
    return ![...this.#world.deletedBlocks.values()].some((group) =>
      group.blocks.some((block) => embeds(block.body, record.id)),
    );
  }

  /**
   * At the cap, or at the caller's share of it, those no body embeds and nobody
   * wrote for an hour give their places up.
   */
  #makeRoom(workspaceId: string, now: number): void {
    const ofWorkspace = (): StoredSyncedBlock[] =>
      [...this.#world.syncedBlocks.values()].filter((item) => item.workspaceId === workspaceId);
    const made = (): number =>
      ofWorkspace().filter((item) => item.createdBy === this.#userId).length;
    const full = (): boolean =>
      ofWorkspace().length >= MAX_SYNCED_BLOCKS_PER_WORKSPACE ||
      made() >= MAX_SYNCED_BLOCKS_PER_CREATOR;
    if (!full()) return;
    for (const item of ofWorkspace()) {
      if (item.updatedAt < now - UNUSED_GRACE_MS && this.#unused(item)) {
        this.#world.syncedBlocks.delete(item.id);
      }
    }
    if (ofWorkspace().length >= MAX_SYNCED_BLOCKS_PER_WORKSPACE) {
      fail(409, 'synced block limit reached', {
        reason: 'synced_block_limit',
        limit: MAX_SYNCED_BLOCKS_PER_WORKSPACE,
      });
    }
    if (made() >= MAX_SYNCED_BLOCKS_PER_CREATOR) {
      fail(409, 'you made as many synced blocks of this workspace as one member makes', {
        reason: 'synced_block_limit',
        limit: MAX_SYNCED_BLOCKS_PER_CREATOR,
      });
    }
  }

  async create(workspaceId: string, input: CreateSyncedBlockInput): Promise<SyncedBlockView> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const source = this.#world.containers.get(input.sourceContainerId);
    if (source?.workspaceId !== workspaceId || source.kind === 'diary') {
      fail(404, 'container not found');
    }
    if (!reads(this.#world, this.#userId, source.id)) fail(404, 'container not found');
    if (!canEditContainer(this.#world, this.#userId, source.id)) fail(403, 'cannot edit container');

    const title = input.title ?? '';
    checkTitle(title);
    const bodyJson = storedBody(input.bodyJson ?? null);
    const now = this.#world.now();
    this.#makeRoom(workspaceId, now);

    const record: StoredSyncedBlock = {
      id: this.#world.newId(),
      workspaceId,
      sourceContainerId: source.id,
      title,
      bodyJson,
      version: 1,
      createdBy: this.#userId,
      createdAt: now,
      updatedAt: now,
    };
    this.#world.syncedBlocks.set(record.id, record);
    return this.#viewOf(record);
  }

  #readable(workspaceId: string, syncedBlockId: string): StoredSyncedBlock {
    const record = this.#world.syncedBlocks.get(syncedBlockId);
    if (record?.workspaceId !== workspaceId) fail(404, 'synced block not found');
    const source = this.#world.containers.get(record.sourceContainerId);
    if (!source || source.kind === 'diary' || !reads(this.#world, this.#userId, source.id)) {
      fail(404, 'synced block not found');
    }
    return record;
  }

  async get(workspaceId: string, syncedBlockId: string): Promise<SyncedBlockView> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    return this.#viewOf(this.#readable(workspaceId, syncedBlockId));
  }

  async update(
    workspaceId: string,
    syncedBlockId: string,
    input: UpdateSyncedBlockInput,
  ): Promise<SyncedBlockView> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const record = this.#readable(workspaceId, syncedBlockId);
    if (!canEditContainer(this.#world, this.#userId, record.sourceContainerId)) {
      fail(403, 'cannot edit synced block');
    }
    if (input.title !== undefined) checkTitle(input.title);
    const bodyJson = input.bodyJson === undefined ? record.bodyJson : storedBody(input.bodyJson);
    if (record.version !== input.expectedVersion) {
      fail(409, 'synced block version conflict', { reason: 'version_conflict' });
    }

    record.version += 1;
    record.bodyJson = bodyJson;
    if (input.title !== undefined) record.title = input.title;
    record.updatedAt = this.#world.now();

    this.#world.tellSyncedBlock(record.sourceContainerId, {
      kind: 'syncedBlock',
      workspaceId,
      syncedBlockId: record.id,
      version: record.version,
      deleted: false,
    });
    return this.#viewOf(record);
  }

  async remove(workspaceId: string, syncedBlockId: string): Promise<void> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const record = this.#world.syncedBlocks.get(syncedBlockId);
    if (record?.workspaceId !== workspaceId) fail(404, 'synced block not found');
    // Its maker, or an administrator of the workspace, removes one that nothing embeds.
    const admin = workspacesOf(this.#world, this.#userId).some(
      (ws) => ws.id === workspaceId && ws.role === 'admin',
    );
    const removesUnused = (record.createdBy === this.#userId || admin) && this.#unused(record);
    if (!removesUnused) {
      this.#readable(workspaceId, syncedBlockId);
      if (!canEditContainer(this.#world, this.#userId, record.sourceContainerId)) {
        fail(403, 'cannot delete synced block');
      }
    }
    this.#world.syncedBlocks.delete(syncedBlockId);
    this.#world.tellSyncedBlock(record.sourceContainerId, {
      kind: 'syncedBlock',
      workspaceId,
      syncedBlockId: record.id,
      version: record.version,
      deleted: true,
    });
  }
}
