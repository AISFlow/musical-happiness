/**
 * TUS v1.0.0 resumable uploads (`creation`, `checksum`, `expiration`, `termination`):
 * opens a session (`POST /uploads`), sends fixed 10 MiB `PATCH` slices (< 100 MiB
 * Cloudflare limit, aligned to the server's 10 MiB R2 part size) with per-slice
 * `Upload-Checksum: sha256 <base64>`, resumes via `HEAD` `Upload-Offset` after
 * transient network drops, and terminates via `DELETE` on abort or failure.
 */
import {
  BackendError,
  type ImportOptions,
  type ImportUploadOptions,
  type UploadedFile,
  type UploadOptions,
} from '../state/backend.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';
import { uploadName } from './upload-name.ts';

/** TUS protocol version sent on every upload request. */
export const TUS_RESUMABLE = '1.0.0';

/** Fixed 10 MiB PATCH slice size (< 100 MiB proxy cap, matches server R2 part size). */
export const TUS_CHUNK_BYTES = 10 * 1024 * 1024;

/**
 * The refusal of a file or an archive over the server's limit, before anything is
 * sent: as the server's own (413, its reason and the limit).
 */
export const tooLarge = (what: 'file' | 'archive', limit: number): BackendError =>
  new BackendError(413, { detail: `the ${what} is too large`, reason: `${what}_too_large`, limit });

const PART_TRIES = 3;
const HEAD_TRIES = 3;
const PART_PAUSE = 500;
const UTF8_ENCODER = new TextEncoder();
const UTF8_DECODER = new TextDecoder();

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

function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function base64ToUtf8(encoded: string): string {
  const binary = atob(encoded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return UTF8_DECODER.decode(bytes);
}

/** Encodes TUS `Upload-Metadata` key/value pairs using UTF-8 base64 values. */
export function encodeTusMetadata(entries: Record<string, string | undefined>): string {
  const pairs: string[] = [];
  for (const [key, value] of Object.entries(entries)) {
    if (value === undefined || value === '') continue;
    pairs.push(`${key} ${bytesToBase64(UTF8_ENCODER.encode(value))}`);
  }
  return pairs.join(',');
}

/** Computes the TUS `Upload-Checksum` header value (`sha256 <base64>`). */
export async function tusChecksum(bytes: Blob): Promise<string> {
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', await bytes.arrayBuffer()));
  return `sha256 ${bytesToBase64(hash)}`;
}

const worthAgain = (error: unknown): boolean =>
  error instanceof BackendError &&
  (error.status === 0 ||
    error.status === 409 ||
    error.status === 500 ||
    error.reason === 'database_busy');

function parseUploadId(response: Response): string {
  const headerId = response.headers.get('Fvoci-Upload-Id');
  if (headerId) return headerId;
  const location = response.headers.get('Location') ?? '';
  const last = location.split('/').filter(Boolean).at(-1);
  if (last) return decodeURIComponent(last);
  throw new BackendError(0, { detail: 'TUS server did not return upload Location' });
}

function parseOffsetHeader(response: Response, fallback: number): number {
  const raw = response.headers.get('Upload-Offset');
  if (!raw) return fallback;
  const parsed = Number.parseInt(raw, 10);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : fallback;
}

interface TusCompleted {
  readonly uploadId: string;
  readonly fileId: string | null;
  readonly fileName: string | null;
}

interface TusHeadState {
  readonly offset: number;
  readonly fileId: string | null;
  readonly fileName: string | null;
}

function parseCompletedHeaders(response: Response): {
  fileId: string | null;
  fileName: string | null;
} {
  const fileId = response.headers.get('Fvoci-File-Id');
  const encodedName = response.headers.get('Fvoci-File-Name-Base64');
  return { fileId, fileName: encodedName ? base64ToUtf8(encodedName) : null };
}

async function probeServerState(
  http: Http,
  workspaceId: string,
  uploadId: string,
  signal: AbortSignal | undefined,
): Promise<TusHeadState | undefined> {
  for (let attempt = 1; attempt <= HEAD_TRIES; attempt += 1) {
    try {
      const head = await http.respond(
        underWorkspace('/uploads/{uploadId}'),
        { workspaceId, uploadId },
        { method: 'HEAD', headers: { 'Tus-Resumable': TUS_RESUMABLE }, signal },
      );
      const raw = head.headers.get('Upload-Offset');
      const parsed = raw ? Number.parseInt(raw, 10) : Number.NaN;
      if (!Number.isFinite(parsed) || parsed < 0) return undefined;
      const { fileId, fileName } = parseCompletedHeaders(head);
      return { offset: parsed, fileId, fileName };
    } catch (error) {
      if (signal?.aborted) throw error;
      if (attempt >= HEAD_TRIES || !worthAgain(error)) return undefined;
      await pause(PART_PAUSE * attempt, signal);
    }
  }
  return undefined;
}

async function terminateQuietly(http: Http, workspaceId: string, uploadId: string): Promise<void> {
  try {
    await http.respond(
      underWorkspace('/uploads/{uploadId}'),
      { workspaceId, uploadId },
      { method: 'DELETE', headers: { 'Tus-Resumable': TUS_RESUMABLE } },
    );
  } catch (error) {
    // 404 means the server already finished or expired the session; log anything else.
    if (!(error instanceof BackendError && error.status === 404)) {
      console.warn('TUS termination cleanup failed', error);
    }
  }
}

/**
 * Executes a full TUS v1.0.0 upload session (`POST` + resumable 10 MiB `PATCH` slices +
 * `HEAD` offset recovery on transient failures + `DELETE` termination on abort/error).
 */
export async function sendTus(
  http: Http,
  workspaceId: string,
  file: File,
  metadata: Record<string, string | undefined>,
  options: UploadOptions & { chunkBytes?: number } = {},
): Promise<TusCompleted> {
  const { signal, onProgress } = options;
  const chunkBytes = options.chunkBytes ?? TUS_CHUNK_BYTES;
  signal?.throwIfAborted();

  const created = await http.respond(
    underWorkspace('/uploads'),
    { workspaceId },
    {
      method: 'POST',
      headers: {
        'Tus-Resumable': TUS_RESUMABLE,
        'Upload-Length': String(file.size),
        'Upload-Metadata': encodeTusMetadata(metadata),
      },
    },
  );
  const uploadId = parseUploadId(created);
  let offset = parseOffsetHeader(created, 0);
  let finishingFinalPatch = false;
  let completedFile: { fileId: string | null; fileName: string | null } =
    parseCompletedHeaders(created);

  try {
    signal?.throwIfAborted();
    let sentAtLeastOnce = false;
    while (offset < file.size || (!sentAtLeastOnce && file.size === 0)) {
      sentAtLeastOnce = true;
      const end = Math.min(file.size, offset + chunkBytes);
      const slice = file.slice(offset, end);
      const checksum = await tusChecksum(slice);
      const isFinal = end >= file.size;

      for (let tries = 1; ; tries += 1) {
        signal?.throwIfAborted();
        finishingFinalPatch = isFinal;
        try {
          const response = await http.respond(
            underWorkspace('/uploads/{uploadId}'),
            { workspaceId, uploadId },
            {
              method: 'PATCH',
              bytes: slice,
              headers: {
                'Tus-Resumable': TUS_RESUMABLE,
                'Upload-Offset': String(offset),
                'Content-Type': 'application/offset+octet-stream',
                'Upload-Checksum': checksum,
              },
              signal,
            },
          );
          offset = parseOffsetHeader(response, end);
          completedFile = parseCompletedHeaders(response);
          break;
        } catch (error) {
          if (tries >= PART_TRIES || !worthAgain(error)) throw error;
          await pause(PART_PAUSE * tries, signal);
          const state = await probeServerState(http, workspaceId, uploadId, signal);
          if (!state) throw error;
          if (state.fileId !== null || state.offset > offset) {
            offset = state.offset;
            if (state.fileId !== null) {
              completedFile = { fileId: state.fileId, fileName: state.fileName };
            }
            break;
          }
        }
      }
      onProgress?.({ sentBytes: offset, totalBytes: file.size });
    }

    return { uploadId, fileId: completedFile.fileId, fileName: completedFile.fileName };
  } catch (error) {
    if (finishingFinalPatch && error instanceof BackendError && error.status === 0) throw error;
    void terminateQuietly(http, workspaceId, uploadId);
    throw error;
  }
}

/** Uploads a board/wiki/container file via TUS v1.0.0 in 10 MiB slices. */
export async function uploadInParts(
  http: Http,
  { workspaceId, containerId }: { workspaceId: string; containerId: string },
  file: File,
  options: UploadOptions & { chunkBytes?: number } = {},
): Promise<UploadedFile> {
  const done = await sendTus(
    http,
    workspaceId,
    file,
    {
      purpose: 'file',
      containerId,
      filename: uploadName(file),
      contentType: file.type || undefined,
    },
    options,
  );
  if (!done.fileId) {
    throw new BackendError(0, { detail: 'TUS upload finished without Fvoci-File-Id' });
  }
  return {
    fileId: done.fileId,
    name: done.fileName ?? uploadName(file),
    size: file.size,
    contentType: file.type || 'application/octet-stream',
  };
}

/** Uploads an archive via TUS v1.0.0 (`purpose=import`) and triggers `importArchive`. */
export async function importInParts(
  http: Http,
  workspaceId: string,
  file: File,
  options: ImportOptions = {},
): Promise<Schemas['ImportSummary']> {
  const { uploadId } = await sendTus(
    http,
    workspaceId,
    file,
    {
      purpose: 'import',
      filename: uploadName(file),
      contentType: file.type || undefined,
    },
    options,
  );
  const request: Schemas['ImportRequest'] = {
    uploadId,
    ...(options.format ? { format: options.format } : {}),
    ...(options.boardId ? { boardId: options.boardId } : {}),
    ...(options.grouping ? { grouping: options.grouping } : {}),
  };
  try {
    return await http.request<Schemas['ImportSummary']>(
      underWorkspace('/archive/import'),
      { workspaceId },
      { method: 'POST', json: request, signal: options.signal, onOut: options.onHeld },
    );
  } catch (error) {
    if (!(error instanceof BackendError && error.status === 0)) {
      void terminateQuietly(http, workspaceId, uploadId);
    }
    throw error;
  }
}

/** Uploads a Day One `.zip` via TUS (`purpose=import`) and triggers `importDiaryDayOne`. */
export async function importDiaryDayOneInParts(
  http: Http,
  workspaceId: string,
  diaryId: string,
  file: File,
  options: ImportUploadOptions = {},
): Promise<Schemas['ImportSummary']> {
  const { uploadId } = await sendTus(
    http,
    workspaceId,
    file,
    {
      purpose: 'import',
      filename: uploadName(file),
      contentType: file.type || undefined,
    },
    options,
  );
  const request: Schemas['ImportDiaryDayOneRequest'] = { diaryId, uploadId };
  try {
    return await http.request<Schemas['ImportSummary']>(
      underWorkspace('/diaries/import'),
      { workspaceId },
      { method: 'POST', json: request, signal: options.signal, onOut: options.onHeld },
    );
  } catch (error) {
    if (!(error instanceof BackendError && error.status === 0)) {
      void terminateQuietly(http, workspaceId, uploadId);
    }
    throw error;
  }
}
