/**
 * Signed uploads (`openSignedUpload`, `signSignedUpload`, `commitSignedUpload`,
 * `cancelSignedUpload`): the file goes to the bucket itself, on URLs the server
 * signs for five minutes, and the server then makes it a file of the board. A
 * file of one part is one `PUT` that the bucket takes once (`If-None-Match: *`);
 * a larger one goes in the parts the server cut, each answered with the `ETag`
 * the commit names it by. Used when the server says `signedUploads`; TUS otherwise.
 *
 * A signed URL is a secret while it lasts: no error made here carries it, or
 * anything the bucket answered beyond its status.
 */
import { BackendError, type UploadedFile, type UploadOptions } from '../state/backend.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';
import { uploadName } from './upload-name.ts';
import { pause, waitBefore, whenThereIsRoom } from './upload-slot.ts';

type SignedPut = Schemas['SignedPut'];

/** How many times a part is sent before the upload fails. */
const PART_TRIES = 3;
const PART_PAUSE = 500;
/** How many parts are signed at once: the server signs at most 32. */
const SIGNED_AT_ONCE = 32;

/** What the bucket answered `request`: its status, and the `ETag` of a part. */
async function sendToBucket(
  request: SignedPut,
  body: Blob,
  signal: AbortSignal | undefined,
): Promise<{ status: number; etag: string | null }> {
  try {
    const response = await fetch(request.url, {
      method: 'PUT',
      body,
      headers: request.headers,
      credentials: 'omit',
      signal,
    });
    // Nothing more of the answer is read: an error of the bucket's names the request.
    await response.body?.cancel();
    return { status: response.status, etag: response.headers.get('ETag') };
  } catch (error) {
    if (signal?.aborted) throw error;
    return { status: 0, etag: null };
  }
}

/** The refusal of the bucket's answer `status`, without anything it said. */
const refused = (status: number): BackendError =>
  new BackendError(status === 0 ? 0 : 500, {
    detail: status === 0 ? 'the bucket did not answer' : `the bucket refused the file (${status})`,
  });

/** Gives up `uploadId`: what was sent is not left to count against the reader. */
async function cancelQuietly(http: Http, workspaceId: string, uploadId: string): Promise<void> {
  try {
    await http.request(
      underWorkspace('/signed-uploads/{uploadId}'),
      { workspaceId, uploadId },
      { method: 'DELETE' },
    );
  } catch (error) {
    if (!(error instanceof BackendError && error.status === 404)) {
      console.warn('a signed upload was not given up', error);
    }
  }
}

/** Signs again the `PUT`s of `parts` of `uploadId` (none: the whole file's). */
async function sign(
  http: Http,
  workspaceId: string,
  uploadId: string,
  parts: number[],
  signal: AbortSignal | undefined,
): Promise<SignedPut[]> {
  const signed = await http.request<Schemas['SignedPuts']>(
    underWorkspace('/signed-uploads/{uploadId}/urls'),
    { workspaceId, uploadId },
    { method: 'POST', json: { parts } satisfies Schemas['SignParts'], signal },
  );
  return signed.requests;
}

/**
 * Sends `body` with `request`, signed again (`resign`) after an answer that may
 * pass: no answer, a URL that ended, or a `429` (R2 takes one write of a key a second,
 * and a `PUT` sent again at once may come too soon). A `412` is the object there
 * already, from a `PUT` whose answer was lost: the commit reads it.
 */
async function sendPart(
  request: SignedPut,
  body: Blob,
  resign: () => Promise<SignedPut>,
  signal: AbortSignal | undefined,
): Promise<string | null> {
  let current = request;
  for (let tries = 1; ; tries += 1) {
    signal?.throwIfAborted();
    const { status, etag } = await sendToBucket(current, body, signal);
    if (status >= 200 && status < 300) return etag;
    if (status === 412 && current.partNumber === 0) return null;
    const mayPass = status === 0 || status === 403 || status === 429 || status >= 500;
    if (tries >= PART_TRIES || !mayPass) throw refused(status);
    await pause(PART_PAUSE * tries, signal);
    if (status === 403 || current.expiresAt <= Date.now()) current = await resign();
  }
}

/** Sends the parts of `file` the server cut, a batch of signed URLs at a time. */
async function sendParts(
  http: Http,
  workspaceId: string,
  opened: Schemas['OpenedSignedUpload'],
  file: File,
  options: UploadOptions,
): Promise<string[]> {
  const { signal, onProgress } = options;
  const etags: string[] = [];
  for (let first = 1; first <= opened.partCount; first += SIGNED_AT_ONCE) {
    const numbers = Array.from(
      { length: Math.min(SIGNED_AT_ONCE, opened.partCount - first + 1) },
      (_, index) => first + index,
    );
    const requests = await sign(http, workspaceId, opened.id, numbers, signal);
    for (const request of requests) {
      const start = (request.partNumber - 1) * opened.partSize;
      const end = Math.min(file.size, start + opened.partSize);
      const resign = async (): Promise<SignedPut> => {
        const [again] = await sign(http, workspaceId, opened.id, [request.partNumber], signal);
        if (!again) throw refused(0);
        return again;
      };
      const etag = await sendPart(request, file.slice(start, end), resign, signal);
      if (!etag) throw new BackendError(500, { detail: 'the bucket did not name the part' });
      etags.push(etag);
      onProgress?.({ sentBytes: end, totalBytes: file.size });
    }
  }
  return etags;
}

/** How long a commit whose answer may yet be the file is sent again for. */
const COMMIT_SENT_FOR = 3 * 60 * 1000;

/**
 * Whether the commit that failed with `error` may yet make the file, sent again as it
 * was: it met no answer (the file may be made already), a fault that may pass, or
 * 429 `uploads_busy` (another commit of the upload at work, or a wait for a turn).
 * Any other answer is the last word on the upload.
 */
const mayYetCommit = (error: unknown): error is BackendError =>
  error instanceof BackendError &&
  (error.status === 0 ||
    [500, 502, 503, 504].includes(error.status) ||
    (error.status === 429 && error.reason === 'uploads_busy'));

/**
 * Commits `uploadId` with `etags`, and again with the same after a failure that may
 * pass (`mayYetCommit`), after the wait `Retry-After` asks and a longer one each time,
 * until `COMMIT_SENT_FOR` is up: a commit sent again after one that made the file
 * answers with that file, so an answer that was lost costs nothing, and what reached
 * the bucket is not sent a second time for a fault that passes.
 */
async function commit(
  http: Http,
  workspaceId: string,
  uploadId: string,
  etags: string[],
  signal: AbortSignal | undefined,
): Promise<Schemas['SignedFile']> {
  const deadline = performance.now() + COMMIT_SENT_FOR;
  for (let tries = 0; ; tries += 1) {
    try {
      return await http.request<Schemas['SignedFile']>(
        underWorkspace('/signed-uploads/{uploadId}/commit'),
        { workspaceId, uploadId },
        { method: 'POST', json: { etags } satisfies Schemas['CommitSignedUpload'] },
      );
    } catch (error) {
      if (!mayYetCommit(error)) throw error;
      const wait = waitBefore(error, tries, deadline);
      if (wait === undefined) throw error;
      await pause(wait, signal);
    }
  }
}

/**
 * Uploads a file of the board `containerId` to the bucket itself, and commits it. Only
 * the opening waits for room (`whenThereIsRoom`): a commit the server was too busy for
 * until its time was up fails the upload, and is not answered by opening another, which
 * could make the file twice.
 */
export async function uploadSigned(
  http: Http,
  { workspaceId, containerId }: { workspaceId: string; containerId: string },
  file: File,
  options: UploadOptions = {},
): Promise<UploadedFile> {
  const { signal, onProgress } = options;
  signal?.throwIfAborted();
  const name = uploadName(file);
  const open = (): Promise<Schemas['OpenedSignedUpload']> =>
    http.request<Schemas['OpenedSignedUpload']>(
      underWorkspace('/signed-uploads'),
      { workspaceId },
      {
        method: 'POST',
        json: {
          containerId,
          name,
          size: file.size,
          contentType: file.type,
        } satisfies Schemas['NewSignedUpload'],
        signal,
      },
    );
  const opened = await whenThereIsRoom(open, signal);
  let committing = false;
  try {
    let etags: string[] = [];
    if (opened.put) {
      const resign = async (): Promise<SignedPut> => {
        const [again] = await sign(http, workspaceId, opened.id, [], signal);
        if (!again) throw refused(0);
        return again;
      };
      await sendPart(opened.put, file, resign, signal);
      onProgress?.({ sentBytes: file.size, totalBytes: file.size });
    } else {
      etags = await sendParts(http, workspaceId, opened, file, options);
    }
    signal?.throwIfAborted();
    committing = true;
    const made = await commit(http, workspaceId, opened.id, etags, signal);
    return {
      fileId: made.fileId,
      name: made.name,
      size: file.size,
      contentType: opened.contentType,
    };
  } catch (error) {
    // Given up when the reader gave it up, or the answer was the last word on it. A
    // commit that may yet have made the file is left: the server ends what stays open.
    if (!(committing && mayYetCommit(error))) {
      void cancelQuietly(http, workspaceId, opened.id);
    }
    throw error;
  }
}
