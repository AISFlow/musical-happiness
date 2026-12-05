/**
 * The files of the backend in memory: an upload, taken in parts as the
 * server takes a large one, and a file read through its board or wiki only.
 */
import type { FileDetails } from '../../editor/files.ts';
import { cleanFilename } from '../../save.ts';
import type { UploadedFile, UploadOptions } from '../backend.ts';

import { memberRole } from './container-access.ts';
import { fail } from './refuse.ts';
import { LIMITS } from './shapes.ts';
import type { StoredFile, World } from './world.ts';

/**
 * Stores `file` with the board or wiki `containerId` as its reader's upload,
 * telling the progress after each part; `enter` is the backend's way into a
 * call, asked before each part (where a test holds or fails it, and a signal
 * gives it up).
 */
export async function storeUpload(
  { world, userId }: { readonly world: World; readonly userId: string },
  containerId: string,
  file: File,
  options: UploadOptions,
  enter: (signal?: AbortSignal) => Promise<void>,
): Promise<UploadedFile> {
  // The name the server keeps (`CleanFilename::parse`).
  const fitted = cleanFilename(file.name);
  if (!('name' in fitted)) fail(400, `the name is none of a file: ${fitted.unfit}`);
  const { name } = fitted;
  if (file.size > LIMITS.fileBytes) {
    fail(413, 'the file is too large', { limit: LIMITS.fileBytes, reason: 'file_too_large' });
  }
  const parts = Math.max(1, Math.ceil(file.size / LIMITS.uploadPartBytes));
  for (let part = 1; part <= parts; part += 1) {
    await enter(options.signal);
    options.onProgress?.({
      sentBytes: Math.min(file.size, part * LIMITS.uploadPartBytes),
      totalBytes: file.size,
    });
  }
  const stored = {
    fileId: world.newId(),
    containerId,
    name,
    size: file.size,
    contentType: file.type || 'application/octet-stream',
    blob: file as Blob,
  };
  world.files.set(stored.fileId, { ...stored, createdAt: world.now(), createdBy: userId });
  const { blob: _blob, containerId: _containerId, ...answer } = stored;
  return answer;
}

/** A file of the board or wiki, for whoever may read it; 404 for one of anything else. */
export function readableFile(
  world: World,
  userId: string,
  containerId: string,
  fileId: string,
): StoredFile {
  memberRole(world, userId, containerId, 'any');
  const file = world.files.get(fileId);
  if (file?.containerId !== containerId) fail(404, 'no such file');
  return file;
}

/** The name and size of such a file. */
export function fileDetailsOf(
  world: World,
  userId: string,
  containerId: string,
  fileId: string,
): FileDetails {
  const { name, size } = readableFile(world, userId, containerId, fileId);
  return { name, size };
}

/** The bytes of such a file; 404 for one the seed only names. */
export function readableBlob(
  world: World,
  userId: string,
  containerId: string,
  fileId: string,
): Blob {
  const { blob } = readableFile(world, userId, containerId, fileId);
  if (!blob) fail(404, 'no such file');
  return blob;
}
