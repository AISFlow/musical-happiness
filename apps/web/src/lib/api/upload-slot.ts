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
  type ImportUploadOptions,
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
/** The longest wait of the client's own choosing, and the shortest. */
const LONGEST_WAIT = 30 * 1000;
const FIRST_WAIT = 2 * 1000;

/**
 * Waits `milliseconds`, or until `signal` gives up, and leaves no listener on the
 * signal behind: one signal lives through every wait of an upload.
 */
export const pause = (milliseconds: number, signal: AbortSignal | undefined): Promise<void> =>
  new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(signal.reason as Error);
      return;
    }
    const giveUp = (): void => {
      clearTimeout(timer);
      reject(signal?.reason as Error);
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', giveUp);
      resolve();
    }, milliseconds);
    signal?.addEventListener('abort', giveUp, { once: true });
  });

/**
 * The wait before a request refused with `error` is sent again for the `tries`th
 * time: what `Retry-After` asks, never less, and at least a wait that doubles each
 * time. `undefined` once it would end after `deadline` (of `performance.now()`):
 * a request sent sooner than the server asks is refused again.
 */
export function waitBefore(
  error: BackendError,
  tries: number,
  deadline: number,
): number | undefined {
  const asked = (error.retryAfter ?? 0) * 1000;
  const wait = Math.max(asked, Math.min(LONGEST_WAIT, FIRST_WAIT * 2 ** tries));
  return performance.now() + wait > deadline ? undefined : wait;
}

/**
 * Runs `send`, and again while the server has no room for it (429: the uploads
 * open, or at work, are at their limit), after the wait `Retry-After` asks and a
 * longer one each time, for a bounded time: the upload stays under way meanwhile,
 * and only fails, with the last refusal, once that time is up. The time is a
 * deadline on a clock that only goes forward, so what the server takes to answer
 * counts against it too. An upload given up is neither sent nor waited for again.
 */
export async function whenThereIsRoom<T>(
  send: () => Promise<T>,
  signal: AbortSignal | undefined,
  waitedFor = ROOM_WAITED_FOR,
): Promise<T> {
  const deadline = performance.now() + waitedFor;
  for (let tries = 0; ; tries += 1) {
    signal?.throwIfAborted();
    try {
      return await send();
    } catch (error) {
      if (!(error instanceof BackendError && error.status === 429)) throw error;
      // Given up while the request was under way: no listener heard it.
      signal?.throwIfAborted();
      const wait = waitBefore(error, tries, deadline);
      if (wait === undefined) throw error;
      await pause(wait, signal);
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
    await this.#turn(options?.signal);
    try {
      // An empty file goes through the server: no bucket takes a signed PUT of nothing.
      if (config.signedUploads && file.size > 0) {
        // It waits for room itself, at its opening alone: what it sent to the bucket
        // and asked the server to commit is not opened and sent a second time.
        const { uploadSigned } = await import('./upload-signed.ts');
        return await uploadSigned(this.#http, where, file, options);
      }
      const send = (): Promise<UploadedFile> => uploadInParts(this.#http, where, file, options);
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
    options?: ImportUploadOptions,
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
