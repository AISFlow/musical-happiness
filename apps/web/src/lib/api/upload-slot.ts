/**
 * Multipart upload and archive import/export helpers with concurrency limiting
 * (`UPLOADS_AT_ONCE = 3`) for `ServerBackend`.
 */
import {
  BackendError,
  type DownloadedFile,
  type DownloadOptions,
  type ImportOptions,
  type ImportSummary,
  type UploadedFile,
  type UploadOptions,
} from '../state/backend.ts';

import type { ClientConfig } from './content-search.ts';
import { downloadWithProgress } from './download.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';
import { importDiaryDayOneInParts, importInParts, tooLarge, uploadInParts } from './upload.ts';

const UPLOADS_AT_ONCE = 3;

/** How long an upload the server has no room for waits, all told, before it fails. */
const ROOM_WAITED_FOR = 3 * 60 * 1000;
/** The longest one wait, and the shortest where the server says none. */
const LONGEST_WAIT = 30 * 1000;
const FIRST_WAIT = 2 * 1000;

const pause = (milliseconds: number, signal: AbortSignal | undefined): Promise<void> =>
  new Promise((resolve, reject) => {
    const timer = setTimeout(resolve, milliseconds);
    signal?.addEventListener(
      'abort',
      () => {
        clearTimeout(timer);
        reject(signal.reason as Error);
      },
      { once: true },
    );
  });

/**
 * Runs `send`, and again while the server has no room for it (429: the uploads
 * open, or at work, are at their limit), after the wait `Retry-After` asks and a
 * longer one each time, for a bounded time: the upload stays under way meanwhile,
 * and only fails, with the last refusal, once that time is up.
 */
export async function whenThereIsRoom<T>(
  send: () => Promise<T>,
  signal: AbortSignal | undefined,
  waitedFor = ROOM_WAITED_FOR,
): Promise<T> {
  let waited = 0;
  for (let tries = 0; ; tries += 1) {
    try {
      return await send();
    } catch (error) {
      if (!(error instanceof BackendError && error.status === 429)) throw error;
      const asked = (error.retryAfter ?? 0) * 1000;
      const wait = Math.min(LONGEST_WAIT, Math.max(asked, FIRST_WAIT * 2 ** tries));
      if (waited + wait > waitedFor) throw error;
      await pause(wait, signal);
      waited += wait;
    }
  }
}

export class ServerTransfers {
  readonly #http: Http;
  readonly #config: ClientConfig;
  #uploading = 0;
  readonly #waiting: (() => void)[] = [];

  constructor(http: Http, config: ClientConfig) {
    this.#http = http;
    this.#config = config;
  }

  async upload(
    workspaceId: string,
    containerId: string,
    file: File,
    options?: UploadOptions,
  ): Promise<UploadedFile> {
    const config = await this.#config.read();
    if (file.size > config.maxFileBytes) throw tooLarge('file', config.maxFileBytes);
    const where = { workspaceId, containerId };
    // An empty file goes through the server: no bucket takes a signed PUT of nothing.
    const send =
      config.signedUploads && file.size > 0
        ? async (): Promise<UploadedFile> => {
            const { uploadSigned } = await import('./upload-signed.ts');
            return uploadSigned(this.#http, where, file, options);
          }
        : (): Promise<UploadedFile> => uploadInParts(this.#http, where, file, options);
    await this.#turn(options?.signal);
    try {
      return await whenThereIsRoom(send, options?.signal);
    } finally {
      this.#release();
    }
  }

  async importArchive(
    workspaceId: string,
    file: File,
    options?: ImportOptions,
  ): Promise<ImportSummary> {
    const limit = (await this.#config.read()).maxImportBytes;
    if (file.size > limit) throw tooLarge('archive', limit);
    await this.#turn(options?.signal);
    try {
      return await importInParts(this.#http, workspaceId, file, options);
    } finally {
      this.#release();
    }
  }

  async importDiaryDayOne(
    workspaceId: string,
    diaryId: string,
    file: File,
    options?: UploadOptions,
  ): Promise<ImportSummary> {
    const limit = (await this.#config.read()).maxImportBytes;
    if (file.size > limit) throw tooLarge('archive', limit);
    await this.#turn(options?.signal);
    try {
      return await importDiaryDayOneInParts(this.#http, workspaceId, diaryId, file, options);
    } finally {
      this.#release();
    }
  }

  exportContainer(
    params: { workspaceId: string; containerId: string },
    options?: DownloadOptions,
  ): Promise<DownloadedFile> {
    return downloadWithProgress(
      this.#http,
      underWorkspace('/containers/{containerId}/archive/export'),
      params,
      'archive.fvoci',
      options,
    );
  }

  exportWorkspace(workspaceId: string, options?: DownloadOptions): Promise<DownloadedFile> {
    return downloadWithProgress(
      this.#http,
      underWorkspace('/archive/export'),
      { workspaceId },
      'archive.fvoci',
      options,
    );
  }

  async #turn(signal: AbortSignal | undefined): Promise<void> {
    while (this.#uploading >= UPLOADS_AT_ONCE) {
      signal?.throwIfAborted();
      await new Promise<void>((resolve, reject) => {
        const giveUp = (): void => {
          const at = this.#waiting.indexOf(wake);
          if (at >= 0) this.#waiting.splice(at, 1);
          reject(signal?.reason as Error);
        };
        const wake = (): void => {
          signal?.removeEventListener('abort', giveUp);
          resolve();
        };
        this.#waiting.push(wake);
        signal?.addEventListener('abort', giveUp, { once: true });
      });
    }
    signal?.throwIfAborted();
    this.#uploading += 1;
  }

  #release(): void {
    this.#uploading -= 1;
    this.#waiting.shift()?.();
  }
}
