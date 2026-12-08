/**
 * In-memory implementation of workspace-scoped bi-directional Synced Blocks,
 * enforcing the exact permission, Diary-isolation, non-nesting, usage-filtering,
 * optimistic-concurrency (`409 version_conflict`), and live-broadcast rules of
 * the Rust server (`crates/server/src/app/synced_blocks.rs`).
 */
import { validateDoc, type DocNode } from '../../editor/schema.ts';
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
import type { World } from './world.ts';

const MAX_SYNCED_BLOCKS_PER_WORKSPACE = 200;
const MAX_USAGES_PER_SYNCED_BLOCK = 200;
const MAX_TITLE_LENGTH = 120;

/** A synced block record held inside `World.syncedBlocks`. */
export interface StoredSyncedBlock {
  id: string;
  workspaceId: string;
  sourceContainerId: string;
  title: string;
  bodyJson: DocNode;
  bodyMarkdown: string;
  version: number;
  createdBy: string;
  createdAt: number;
  updatedAt: number;
  usages: { containerId: string; blockId: string; updatedAt: number }[];
}

function containsSyncedBlock(node: DocNode): boolean {
  if (node.type === SYNCED_BLOCK) return true;
  if (!Array.isArray(node.content)) return false;
  return node.content.some((child) => containsSyncedBlock(child));
}

function validateSyncedBody(body: DocNode): void {
  if (validateDoc(body).length > 0) fail(400, 'invalid synced block body');
  if (containsSyncedBlock(body)) {
    fail(400, 'synced blocks cannot contain nested synced blocks', {
      reason: 'nested_synced_block',
    });
  }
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

  #viewOf(record: StoredSyncedBlock): SyncedBlockView {
    const usages: SyncedBlockUsage[] = [];
    for (const usage of record.usages) {
      const container = this.#world.containers.get(usage.containerId);
      const block = this.#world.blocks.get(usage.blockId);
      if (!container || !block || container.kind === 'diary') continue;
      if (!reads(this.#world, this.#userId, container.id)) continue;
      usages.push({
        containerId: container.id,
        containerKind: container.kind,
        containerTitle: container.title,
        blockId: block.id,
        blockType: block.type,
        blockTitle: block.title,
        updatedAt: usage.updatedAt,
      });
    }
    return {
      id: record.id,
      workspaceId: record.workspaceId,
      sourceContainerId: record.sourceContainerId,
      title: record.title,
      bodyJson: copy(record.bodyJson),
      bodyMarkdown: record.bodyMarkdown,
      version: record.version,
      canEdit: canEditContainer(this.#world, this.#userId, record.sourceContainerId),
      createdBy: record.createdBy,
      createdAt: record.createdAt,
      updatedAt: record.updatedAt,
      usages,
    };
  }

  async create(workspaceId: string, input: CreateSyncedBlockInput): Promise<SyncedBlockView> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const source = this.#world.containers.get(input.sourceContainerId);
    if (source?.workspaceId !== workspaceId) fail(404, 'container not found');
    if (source.kind === 'diary') fail(400, 'synced blocks are not allowed in diaries');
    if (!reads(this.#world, this.#userId, source.id)) fail(404, 'container not found');
    if (!canEditContainer(this.#world, this.#userId, source.id)) fail(403, 'cannot edit container');

    const title = (input.title ?? '').trim();
    if (title.length > MAX_TITLE_LENGTH) fail(400, 'title too long');
    validateSyncedBody(input.bodyJson);

    const existing = [...this.#world.syncedBlocks.values()].filter(
      (item) => item.workspaceId === workspaceId,
    );
    if (existing.length >= MAX_SYNCED_BLOCKS_PER_WORKSPACE) {
      fail(409, 'synced block limit reached', { reason: 'synced_block_limit' });
    }

    const now = this.#world.now();
    const usages: StoredSyncedBlock['usages'] = [];
    if (input.blockId !== undefined) {
      const hostBlock = this.#world.blocks.get(input.blockId);
      if (hostBlock?.containerId !== source.id) fail(404, 'block not found');
      usages.push({ containerId: source.id, blockId: hostBlock.id, updatedAt: now });
    }

    const record: StoredSyncedBlock = {
      id: this.#world.newId(),
      workspaceId,
      sourceContainerId: source.id,
      title,
      bodyJson: copy(input.bodyJson),
      bodyMarkdown: input.bodyMarkdown ?? '',
      version: 1,
      createdBy: this.#userId,
      createdAt: now,
      updatedAt: now,
      usages,
    };
    this.#world.syncedBlocks.set(record.id, record);
    return this.#viewOf(record);
  }

  async get(workspaceId: string, syncedBlockId: string): Promise<SyncedBlockView> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const record = this.#world.syncedBlocks.get(syncedBlockId);
    if (record?.workspaceId !== workspaceId) fail(404, 'synced block not found');
    const source = this.#world.containers.get(record.sourceContainerId);
    if (!source || source.kind === 'diary' || !reads(this.#world, this.#userId, source.id)) {
      fail(404, 'synced block not found');
    }
    return this.#viewOf(record);
  }

  async update(
    workspaceId: string,
    syncedBlockId: string,
    input: UpdateSyncedBlockInput,
  ): Promise<SyncedBlockView> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const record = this.#world.syncedBlocks.get(syncedBlockId);
    if (record?.workspaceId !== workspaceId) fail(404, 'synced block not found');
    const source = this.#world.containers.get(record.sourceContainerId);
    if (!source || source.kind === 'diary' || !reads(this.#world, this.#userId, source.id)) {
      fail(404, 'synced block not found');
    }
    if (!canEditContainer(this.#world, this.#userId, source.id)) {
      fail(403, 'cannot edit synced block');
    }
    if (input.title !== undefined && input.title.trim().length > MAX_TITLE_LENGTH) {
      fail(400, 'title too long');
    }
    validateSyncedBody(input.bodyJson);
    if (record.version !== input.expectedVersion) {
      fail(409, 'synced block version conflict', { reason: 'version_conflict' });
    }

    record.version += 1;
    record.bodyJson = copy(input.bodyJson);
    if (input.bodyMarkdown !== undefined) record.bodyMarkdown = input.bodyMarkdown;
    if (input.title !== undefined) record.title = input.title.trim();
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
    if (!reads(this.#world, this.#userId, record.sourceContainerId)) {
      fail(404, 'synced block not found');
    }
    if (!canEditContainer(this.#world, this.#userId, record.sourceContainerId)) {
      fail(403, 'cannot delete synced block');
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

  async attachUsage(
    workspaceId: string,
    syncedBlockId: string,
    containerId: string,
    blockId: string,
  ): Promise<void> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const record = this.#world.syncedBlocks.get(syncedBlockId);
    if (record?.workspaceId !== workspaceId) fail(404, 'synced block not found');
    if (!reads(this.#world, this.#userId, record.sourceContainerId)) {
      fail(404, 'synced block not found');
    }
    const target = this.#world.containers.get(containerId);
    if (target?.workspaceId !== workspaceId) fail(404, 'container not found');
    if (target.kind === 'diary') fail(400, 'synced blocks cannot attach to diaries');
    if (!canEditContainer(this.#world, this.#userId, target.id)) {
      fail(403, 'cannot edit target container');
    }
    const block = this.#world.blocks.get(blockId);
    if (block?.containerId !== target.id) fail(404, 'block not found');
    const now = this.#world.now();
    const existing = record.usages.find((item) => item.blockId === blockId);
    if (existing) {
      existing.containerId = target.id;
      existing.updatedAt = now;
    } else {
      if (record.usages.length >= MAX_USAGES_PER_SYNCED_BLOCK) {
        fail(409, 'synced block usage limit reached', { reason: 'synced_block_limit' });
      }
      record.usages.push({ containerId: target.id, blockId, updatedAt: now });
    }
    this.#world.tellSyncedBlock(record.sourceContainerId, {
      kind: 'syncedBlock',
      workspaceId,
      syncedBlockId: record.id,
      version: record.version,
      deleted: false,
    });
  }

  async detachUsage(workspaceId: string, syncedBlockId: string, blockId: string): Promise<void> {
    await this.#gate();
    this.#assertWorkspace(workspaceId);
    const record = this.#world.syncedBlocks.get(syncedBlockId);
    if (record?.workspaceId !== workspaceId) fail(404, 'synced block not found');
    const usage = record.usages.find((item) => item.blockId === blockId);
    const canSource = canEditContainer(this.#world, this.#userId, record.sourceContainerId);
    const canHost = usage ? canEditContainer(this.#world, this.#userId, usage.containerId) : false;
    if (!canSource && !canHost) {
      if (!reads(this.#world, this.#userId, record.sourceContainerId)) {
        fail(404, 'synced block not found');
      }
      fail(403, 'cannot detach synced block usage');
    }
    record.usages = record.usages.filter((item) => item.blockId !== blockId);
    this.#world.tellSyncedBlock(record.sourceContainerId, {
      kind: 'syncedBlock',
      workspaceId,
      syncedBlockId: record.id,
      version: record.version,
      deleted: false,
    });
  }
}
