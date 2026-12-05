/**
 * The files of the backend in memory: an upload, taken in parts as the
 * server takes a large one, and a file read through its board or wiki only.
 */
import type { FileDetails } from '../../editor/files.ts';
import type { UploadedFile, UploadOptions } from '../backend.ts';

import { memberRole } from './container-access.ts';
import { fail } from './refuse.ts';
import { LIMITS } from './shapes.ts';
import type { StoredFile, World } from './world.ts';

/** The most bytes of UTF-8 a name keeps, and the most a sent name may have (`CleanFilename`). */
const NAME_BYTES = 255;
const SENT_NAME_BYTES = 4096;
/** The most bytes of an extension a cut keeps, its dot with it. */
const EXTENSION_BYTES = 17;
/**
 * The code points, beside the control characters, that a name refuses as the server's
 * `is_invisible_or_control` does: those that show nothing, break a line or turn the text
 * around, and the tag characters.
 */
const HIDDEN: readonly (readonly [number, number])[] = [
  [0xad, 0xad],
  [0x34f, 0x34f],
  [0x61c, 0x61c],
  [0x115f, 0x1160],
  [0x180e, 0x180e],
  [0x2800, 0x2800],
  [0x3164, 0x3164],
  [0xffa0, 0xffa0],
  [0x200b, 0x200f],
  [0x2028, 0x202e],
  [0x2060, 0x206f],
  [0xfeff, 0xfeff],
  [0xfff0, 0xfffb],
  [0x1bca0, 0x1bca3],
  [0x1d173, 0x1d17a],
  [0xe0000, 0xe00ff],
  [0xe01f0, 0xe0fff],
];

const utf8 = new TextEncoder();
const bytesOf = (text: string): number => utf8.encode(text).length;

/** Whether `character` is a control character (`Cc`) or one of {@link HIDDEN}. */
function isHidden(character: string): boolean {
  const point = character.codePointAt(0) ?? 0;
  const control = point < 0x20 || (point >= 0x7f && point <= 0x9f);
  return control || HIDDEN.some(([from, to]) => point >= from && point <= to);
}

const isPlainLetter = (character: string): boolean =>
  (character >= '0' && character <= '9') ||
  (character >= 'A' && character <= 'Z') ||
  (character >= 'a' && character <= 'z');

/** Where the extension a cut keeps begins: a last `.` after something, then 1 to 16 letters or digits. */
function extensionAt(name: string): number | undefined {
  const dot = name.lastIndexOf('.');
  const letters = name.slice(dot + 1);
  const plain =
    dot > 0 &&
    letters !== '' &&
    name.length - dot <= EXTENSION_BYTES &&
    Array.from(letters).every(isPlainLetter);
  return plain ? dot : undefined;
}

/** `name` cut to {@link NAME_BYTES} between its characters as they show, before its extension. */
function cut(name: string): string {
  if (bytesOf(name) <= NAME_BYTES) return name;
  const dot = extensionAt(name);
  const stem = dot === undefined ? name : name.slice(0, dot);
  const extension = dot === undefined ? '' : name.slice(dot);
  const room = NAME_BYTES - bytesOf(extension);
  let kept = '';
  const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(stem);
  for (const { segment } of graphemes) {
    if (bytesOf(kept + segment) > room) break;
    kept += segment;
  }
  if (kept === '') {
    for (const character of stem) {
      if (bytesOf(kept + character) > room) break;
      kept += character;
    }
  }
  return kept + extension;
}

/**
 * The name the server keeps of a file sent as `sent` (`CleanFilename::parse`): its last
 * segment, parted by `/` or `\`, composed and cut to 255 bytes; `undefined` for one of more
 * than 4096 bytes, with a control or hidden character anywhere, or whose last segment is
 * blank, `.` or `..`.
 */
function fileNameOf(sent: string): string | undefined {
  if (bytesOf(sent) > SENT_NAME_BYTES || Array.from(sent).some(isHidden)) return undefined;
  const parted = Math.max(sent.lastIndexOf('/'), sent.lastIndexOf('\\'));
  const name = cut(sent.slice(parted + 1).normalize('NFC'));
  return name.trim() === '' || name === '.' || name === '..' ? undefined : name;
}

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
  const name = fileNameOf(file.name);
  if (name === undefined) fail(400, 'the name is none of a file');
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
