/**
 * Lazy server client for `/w/{workspaceId}/migrations/{inspect,commit}` (`Wave 29W`).
 *
 * Uploads the user's file once via resumable TUS v1.0.0 (`purpose=import`), runs
 * read-only dry-run inspection against the staged `uploadId`, commits with optional
 * `authorMap` and `skipDuplicates`, and terminates uncommitted sessions via `DELETE`.
 */
import { BackendError, type UploadOptions } from '../state/backend.ts';
import type {
  CommitMigrationInput,
  CommitMigrationResponse,
  MigrationHubApi,
  PreparedMigrationUpload,
} from '../state/migration-types.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';
import { sendTus, TUS_RESUMABLE } from './upload.ts';
import { uploadName } from './upload-name.ts';

export class ServerMigrations implements MigrationHubApi {
  readonly #http: Http;
  readonly #learn: (containers: readonly { id: string; workspaceId: string }[]) => void;

  constructor(
    http: Http,
    learn: (containers: readonly { id: string; workspaceId: string }[]) => void,
  ) {
    this.#http = http;
    this.#learn = learn;
  }

  async uploadAndInspect(
    workspaceId: string,
    file: File,
    options: UploadOptions = {},
  ): Promise<PreparedMigrationUpload> {
    const cleanName = uploadName(file);
    const { uploadId } = await sendTus(
      this.#http,
      workspaceId,
      file,
      {
        purpose: 'import',
        filename: cleanName,
        contentType: file.type || undefined,
      },
      options,
    );

    const request: Schemas['InspectMigrationRequest'] = { uploadId };
    try {
      const inspection = await this.#http.request<Schemas['InspectMigrationResponse']>(
        underWorkspace('/migrations/inspect'),
        { workspaceId },
        { method: 'POST', json: request, signal: options.signal },
      );
      return {
        uploadId,
        fileName: cleanName,
        fileBytes: file.size,
        inspection,
      };
    } catch (error) {
      // The caller gets no `uploadId` from a failed inspection, so nothing else would end
      // the session: it would hold its bytes and a place among the open uploads until it
      // expired. `discardUpload` reports its own failures.
      void this.discardUpload(workspaceId, uploadId);
      throw error;
    }
  }

  async commit(
    workspaceId: string,
    input: CommitMigrationInput,
    signal?: AbortSignal,
  ): Promise<CommitMigrationResponse> {
    const body: Schemas['CommitMigrationRequest'] = {
      uploadId: input.uploadId,
      ...(input.format ? { format: input.format } : {}),
      ...(input.authorMap ? { authorMap: { ...input.authorMap } } : {}),
      ...(input.skipDuplicates !== undefined ? { skipDuplicates: input.skipDuplicates } : {}),
      ...(input.keepScheduling !== undefined ? { keepScheduling: input.keepScheduling } : {}),
    };
    const response = await this.#http.request<Schemas['CommitMigrationResponse']>(
      underWorkspace('/migrations/commit'),
      { workspaceId },
      { method: 'POST', json: body, signal },
    );
    this.#learn(
      response.createdContainers.map((container) => ({
        id: container.id,
        workspaceId,
      })),
    );
    return response;
  }

  async discardUpload(workspaceId: string, uploadId: string): Promise<void> {
    try {
      await this.#http.respond(
        underWorkspace('/uploads/{uploadId}'),
        { workspaceId, uploadId },
        { method: 'DELETE', headers: { 'Tus-Resumable': TUS_RESUMABLE } },
      );
    } catch (error) {
      if (!(error instanceof BackendError && error.status === 404)) {
        console.warn('Migration TUS cleanup failed', error);
      }
    }
  }
}
