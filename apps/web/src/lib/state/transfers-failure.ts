/**
 * Why a transfer failed (`transfers.svelte.ts`), from what it failed with: what an
 * upload's card says, whether it can be sent again, and whether an import may still
 * be going on where the server held it.
 */
import { isBackendError } from './backend.ts';

/** Why an upload failed, for the words that say it (`failureOf`). */
export type UploadFailure =
  /** Larger than the server takes (413; `limit` says how large it may be). */
  | 'too-large'
  /** The server takes no file of this name (400 naming the `Upload-Metadata` header). */
  | 'refused'
  /** No answer: the connection dropped. */
  | 'network'
  /** No longer the reader's to add to (403), or no longer there (404). */
  | 'forbidden'
  /** The reader has as many uploads open as one may (429 `too_many_uploads`). */
  | 'busy'
  /** Not now: the server had no room for it (429, but for the reader's own uploads). */
  | 'room'
  /** The organization's logical storage quota is full (507 `storage_full`). */
  | 'storage-full'
  /** More than the organization's plan stores: of one file, or of them all (403 `plan_limit`). */
  | 'plan'
  /** What it was going up for closed before it was in (a body's image or file). */
  | 'left'
  /** Given up once it was in already (attached), and not taken out again: it stays there. */
  | 'kept'
  | 'failed';

/**
 * What an upload's `send` throws when it was given up only once it had done
 * its work (a file attached), and that could not be undone: the upload comes
 * back to say it stays where it went.
 */
export class UploadKept extends Error {
  constructor(cause: unknown) {
    super('given up once it was in, and not taken out again', { cause });
    this.name = 'UploadKept';
  }
}

/** Why an upload failed, from what it failed with. */
export function failureOf(error: unknown): { failure: UploadFailure; limit?: number } {
  if (!isBackendError(error)) return { failure: 'failed' };
  switch (error.status) {
    case 0:
      return { failure: 'network' };
    case 400:
      // Only the name is the reader's to change: a refusal of anything else, a stalled
      // part, say, is a failure on the way.
      return {
        failure: error.errors.some((one) => one.header === 'Upload-Metadata')
          ? 'refused'
          : 'failed',
      };
    case 403:
      return { failure: error.reason === 'plan_limit' ? 'plan' : 'forbidden' };
    case 404:
      return { failure: 'forbidden' };
    case 413:
      return error.reason === 'storage_full'
        ? { failure: 'storage-full' }
        : error.limit
          ? { failure: 'too-large', limit: error.limit }
          : { failure: 'too-large' };
    case 429:
      return { failure: error.reason === 'too_many_uploads' ? 'busy' : 'room' };
    case 507:
      return { failure: 'storage-full' };
    default:
      return { failure: 'failed' };
  }
}

/**
 * The failures that sending the same file again may get past: the connection,
 * the uploads open, something the server did not say. Not a file too large, a
 * name refused, or a card that is no longer the reader's.
 */
export const PASSING: readonly UploadFailure[] = ['network', 'busy', 'room', 'failed'];

/**
 * Whether an import the server held ended with its answer lost: none came (the
 * connection), or a gateway's in its place (no problem of the server's own).
 */
export const unanswered = (error: unknown): boolean =>
  isBackendError(error) &&
  (error.status === 0 || (error.status >= 500 && error.type === 'about:blank'));
