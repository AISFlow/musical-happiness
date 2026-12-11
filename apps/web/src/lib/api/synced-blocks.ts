/**
 * Lazy server client for workspace-scoped Synced Blocks
 * (`/api/v1/w/{workspaceId}/synced-blocks/*`).
 */
import type { DocNode } from '../editor/schema.ts';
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
    version: raw.version,
    canEdit: raw.canEdit,
    createdBy: raw.createdBy,
    createdAt: raw.createdAt,
    updatedAt: raw.updatedAt,
    usages: raw.usages.map(usageOf),
  };
}

/** A body as the contract sends it: `null` for none. */
function wireBody(body: DocNode | null): Schemas['Body'] | null {
  return body as unknown as Schemas['Body'] | null;
}

export class ServerSyncedBlocks implements SyncedBlocks {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async create(workspaceId: string, input: CreateSyncedBlockInput): Promise<SyncedBlockView> {
    const json: Schemas['CreateSyncedBlockRequest'] = {
      sourceContainerId: input.sourceContainerId,
      ...(input.bodyJson !== undefined ? { bodyJson: wireBody(input.bodyJson) } : {}),
      ...(input.title !== undefined ? { title: input.title } : {}),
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
    account?: string,
  ): Promise<SyncedBlockView> {
    const json: Schemas['UpdateSyncedBlockRequest'] = {
      expectedVersion: input.expectedVersion,
      ...(input.bodyJson !== undefined ? { bodyJson: wireBody(input.bodyJson) } : {}),
      ...(input.title !== undefined ? { title: input.title } : {}),
    };
    const raw = await this.#http.request<Schemas['SyncedBlockView']>(
      underWorkspace('/synced-blocks/{syncedBlockId}'),
      { workspaceId, syncedBlockId },
      {
        method: 'PUT',
        json,
        // The view keeps a body the server did not read and sends it again itself.
        resends: false,
        ...(account === undefined ? {} : { account }),
      },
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
}
