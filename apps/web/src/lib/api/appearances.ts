/**
 * Lazy server client for page/container appearances (`icon` + `cover`) and
 * SSRF-safe `/bookmarks/unfurl`. Loaded on demand via `ServerRequests.pageAppearances`.
 */
import type {
  AppearanceTargetKind,
  PageAppearance,
  PageAppearancesApi,
  PutAppearanceInput,
  UnfurledBookmark,
} from '../state/appearance-types.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';
import { fileForm } from './upload-name.ts';

export class ServerPageAppearances implements PageAppearancesApi {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  get(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    signal?: AbortSignal,
  ): Promise<PageAppearance> {
    return this.#http.request<Schemas['PageAppearance']>(
      underWorkspace('/appearances/{targetKind}/{targetId}'),
      { workspaceId, targetKind, targetId },
      { signal },
    );
  }

  put(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    input: PutAppearanceInput,
  ): Promise<PageAppearance> {
    const body: Schemas['PutAppearanceRequest'] = {
      ...(input.icon !== undefined ? { icon: input.icon } : {}),
      ...(input.coverKind !== undefined ? { coverKind: input.coverKind } : {}),
      ...(input.coverPreset !== undefined ? { coverPreset: input.coverPreset } : {}),
      ...(input.coverPosition !== undefined ? { coverPosition: input.coverPosition } : {}),
    };
    return this.#http.request<Schemas['PageAppearance']>(
      underWorkspace('/appearances/{targetKind}/{targetId}'),
      { workspaceId, targetKind, targetId },
      { method: 'PUT', json: body },
    );
  }

  async remove(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
  ): Promise<void> {
    await this.#http.request(
      underWorkspace('/appearances/{targetKind}/{targetId}'),
      { workspaceId, targetKind, targetId },
      { method: 'DELETE' },
    );
  }

  uploadCover(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    file: File,
  ): Promise<PageAppearance> {
    return this.#http.request<Schemas['PageAppearance']>(
      underWorkspace('/appearances/{targetKind}/{targetId}/cover'),
      { workspaceId, targetKind, targetId },
      { method: 'PUT', form: fileForm(file) },
    );
  }

  coverUrl(
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
    updatedAt?: number,
  ): string {
    return this.#http.url(
      underWorkspace('/appearances/{targetKind}/{targetId}/cover'),
      { workspaceId, targetKind, targetId },
      updatedAt ? { v: updatedAt } : {},
    );
  }

  unfurlBookmark(
    workspaceId: string,
    url: string,
    containerId?: string,
  ): Promise<UnfurledBookmark> {
    const body: Schemas['UnfurlBookmarkRequest'] = {
      url,
      ...(containerId !== undefined ? { containerId } : {}),
    };
    return this.#http.request<Schemas['UnfurledBookmark']>(
      underWorkspace('/bookmarks/unfurl'),
      { workspaceId },
      { method: 'POST', json: body },
    );
  }
}
