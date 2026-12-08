/**
 * Lazy server client for workspace-scoped bi-directional Synced Blocks
 * (`/api/v1/w/{workspaceId}/synced-blocks/*`).
 */
import type {
  CreateSyncedBlockInput,
  SyncedBlocks,
  SyncedBlockUsage,
  SyncedBlockView,
  UpdateSyncedBlockInput,
} from '../state/synced-block-types.ts';

import { bodyOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

function usageOf(raw: Schemas['SyncedBlockUsage']): SyncedBlockUsage {
  return {
    containerId: raw.containerId,
    containerKind: raw.containerKind,
    containerTitle: raw.containerTitle,
    blockId: raw.blockId,
    blockType: raw.blockType,
    blockTitle: raw.blockTitle,
    updatedAt: raw.updatedAt,
  };
}

function viewOf(raw: Schemas['SyncedBlockView']): SyncedBlockView {
  return {
    id: raw.id,
    workspaceId: raw.workspaceId,
    sourceContainerId: raw.sourceContainerId,
    title: raw.title,
    bodyJson: bodyOf(raw.bodyJson),
    bodyMarkdown: raw.bodyMarkdown,
    version: raw.version,
    canEdit: raw.canEdit,
    createdBy: raw.createdBy,
    createdAt: raw.createdAt,
    updatedAt: raw.updatedAt,
    usages: raw.usages.map(usageOf),
  };
}

export class ServerSyncedBlocks implements SyncedBlocks {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async create(workspaceId: string, input: CreateSyncedBlockInput): Promise<SyncedBlockView> {
    const json: Schemas['CreateSyncedBlockRequest'] = {
      sourceContainerId: input.sourceContainerId,
      bodyJson: input.bodyJson as unknown as Schemas['Body'],
      ...(input.blockId !== undefined ? { blockId: input.blockId } : {}),
      ...(input.title !== undefined ? { title: input.title } : {}),
      ...(input.bodyMarkdown !== undefined ? { bodyMarkdown: input.bodyMarkdown } : {}),
    };
    const raw = await this.#http.request<Schemas['SyncedBlockView']>(
      underWorkspace('/synced-blocks'),
      { workspaceId },
      { method: 'POST', json },
    );
    return viewOf(raw);
  }

  async get(workspaceId: string, syncedBlockId: string): Promise<SyncedBlockView> {
    const raw = await this.#http.request<Schemas['SyncedBlockView']>(
      underWorkspace('/synced-blocks/{syncedBlockId}'),
      { workspaceId, syncedBlockId },
    );
    return viewOf(raw);
  }

  async update(
    workspaceId: string,
    syncedBlockId: string,
    input: UpdateSyncedBlockInput,
  ): Promise<SyncedBlockView> {
    const json: Schemas['UpdateSyncedBlockRequest'] = {
      expectedVersion: input.expectedVersion,
      bodyJson: input.bodyJson as unknown as Schemas['Body'],
      ...(input.title !== undefined ? { title: input.title } : {}),
      ...(input.bodyMarkdown !== undefined ? { bodyMarkdown: input.bodyMarkdown } : {}),
    };
    const raw = await this.#http.request<Schemas['SyncedBlockView']>(
      underWorkspace('/synced-blocks/{syncedBlockId}'),
      { workspaceId, syncedBlockId },
      { method: 'PUT', json },
    );
    return viewOf(raw);
  }

  async remove(workspaceId: string, syncedBlockId: string): Promise<void> {
    await this.#http.request(
      underWorkspace('/synced-blocks/{syncedBlockId}'),
      { workspaceId, syncedBlockId },
      { method: 'DELETE' },
    );
  }

  async attachUsage(
    workspaceId: string,
    syncedBlockId: string,
    containerId: string,
    blockId: string,
  ): Promise<void> {
    const json: Schemas['AttachSyncedBlockUsageRequest'] = { containerId, blockId };
    await this.#http.request(
      underWorkspace('/synced-blocks/{syncedBlockId}/usages'),
      { workspaceId, syncedBlockId },
      { method: 'POST', json },
    );
  }

  async detachUsage(workspaceId: string, syncedBlockId: string, blockId: string): Promise<void> {
    await this.#http.request(
      underWorkspace('/synced-blocks/{syncedBlockId}/usages/{blockId}'),
      { workspaceId, syncedBlockId, blockId },
      { method: 'DELETE' },
    );
  }
}
