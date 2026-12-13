/**
 * Zero-dependency browser stored-ZIP builder for importing local Markdown /
 * Obsidian / Notion folders through the bounded streaming `.zip` importer.
 *
 * Uses UTF-8 filename flag (bit 11 / 0x0800) and standard IEEE 802.3 CRC-32
 * with hard client-side entry and byte caps matching the server's bounds.
 */

import { IMPORTS } from '$lib/api/contract-bounds.ts';

export const MAX_FOLDER_FILES = IMPORTS.maxEntries;
/** Fallback matching server `DEFAULT_MAX_IMPORT_BYTES` when runtime `ClientConfig.maxImportBytes` is unavailable. */
export const DEFAULT_MAX_IMPORT_BYTES = 256 * 1024 * 1024;
const UTF8_FLAG = 0x0800;

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i += 1) {
    let c = i;
    for (let k = 0; k < 8; k += 1) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc = (CRC_TABLE[(crc ^ byte) & 0xff] ?? 0) ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function cleanRelativePath(file: File): string {
  const raw = (file.webkitRelativePath || file.name).replaceAll('\\', '/').normalize('NFC');
  const segments = raw
    .split('/')
    .map((part) => part.trim())
    .filter((part) => part !== '' && part !== '.' && part !== '..');
  return segments.join('/');
}

interface EntryRecord {
  nameBytes: ArrayBuffer;
  crc: number;
  size: number;
  offset: number;
}

export type PackFolderError = 'empty' | 'too_large';

/**
 * What becomes of the files and folders inside the chosen folder whose names begin
 * with a dot: `leave-out` for a vault, whose `.obsidian/` (plugin settings, some
 * with tokens), `.git/` and `.trash/` are no notes and which the server's import
 * skips too. They are then neither counted toward the bounds nor sent.
 */
export type HiddenEntries = 'keep' | 'leave-out';

function packed(rel: string, hidden: HiddenEntries): boolean {
  if (rel === '') return false;
  const segments = rel.split('/');
  if (segments.some((seg) => seg === '.DS_Store' || seg === '__MACOSX')) return false;
  // The first is the chosen folder itself, which the server takes away as the
  // vault's wrapper before it looks for dots.
  return hidden === 'keep' || !segments.slice(1).some((seg) => seg.startsWith('.'));
}

/**
 * Packs a browser `FileList` from `<input webkitdirectory>` into a stored `.zip`
 * `File`, preserving nested folder hierarchy and UTF-8 names.
 */
export async function packFolderAsZip(
  files: FileList,
  hidden: HiddenEntries = 'keep',
  maxBytes = DEFAULT_MAX_IMPORT_BYTES,
): Promise<File | PackFolderError> {
  const list = Array.from(files).filter((file) => packed(cleanRelativePath(file), hidden));
  if (list.length === 0) return 'empty';
  if (list.length > MAX_FOLDER_FILES) return 'too_large';

  const byteLimit = Number.isFinite(maxBytes) && maxBytes > 0 ? maxBytes : DEFAULT_MAX_IMPORT_BYTES;
  let totalBytes = 0;
  for (const file of list) {
    totalBytes += file.size;
    if (totalBytes > byteLimit) return 'too_large';
  }

  const encoder = new TextEncoder();
  const parts: BlobPart[] = [];
  const entries: EntryRecord[] = [];
  let offset = 0;

  for (const file of list) {
    const rel = cleanRelativePath(file);
    const encodedName = encoder.encode(rel);
    const nameBuf = encodedName.buffer.slice(
      encodedName.byteOffset,
      encodedName.byteOffset + encodedName.byteLength,
    );
    const dataBuf = await file.arrayBuffer();
    const crc = crc32(new Uint8Array(dataBuf));

    const local = new DataView(new ArrayBuffer(30));
    local.setUint32(0, 0x04034b50, true);
    local.setUint16(4, 20, true);
    local.setUint16(6, UTF8_FLAG, true);
    local.setUint16(8, 0, true); // stored (uncompressed)
    local.setUint16(10, 0, true);
    local.setUint16(12, 0, true);
    local.setUint32(14, crc, true);
    local.setUint32(18, dataBuf.byteLength, true);
    local.setUint32(22, dataBuf.byteLength, true);
    local.setUint16(26, nameBuf.byteLength, true);
    local.setUint16(28, 0, true);

    entries.push({ nameBytes: nameBuf, crc, size: dataBuf.byteLength, offset });
    parts.push(local.buffer, nameBuf, dataBuf);
    offset += 30 + nameBuf.byteLength + dataBuf.byteLength;
  }

  const centralStart = offset;
  let centralSize = 0;
  for (const entry of entries) {
    const header = new DataView(new ArrayBuffer(46));
    header.setUint32(0, 0x02014b50, true);
    header.setUint16(4, 20, true);
    header.setUint16(6, 20, true);
    header.setUint16(8, UTF8_FLAG, true);
    header.setUint16(10, 0, true);
    header.setUint16(12, 0, true);
    header.setUint16(14, 0, true);
    header.setUint32(16, entry.crc, true);
    header.setUint32(20, entry.size, true);
    header.setUint32(24, entry.size, true);
    header.setUint16(28, entry.nameBytes.byteLength, true);
    header.setUint16(30, 0, true);
    header.setUint16(32, 0, true);
    header.setUint16(34, 0, true);
    header.setUint16(36, 0, true);
    header.setUint32(38, 0, true);
    header.setUint32(42, entry.offset, true);
    parts.push(header.buffer, entry.nameBytes);
    centralSize += 46 + entry.nameBytes.byteLength;
  }

  const end = new DataView(new ArrayBuffer(22));
  end.setUint32(0, 0x06054b50, true);
  end.setUint16(4, 0, true);
  end.setUint16(6, 0, true);
  end.setUint16(8, entries.length, true);
  end.setUint16(10, entries.length, true);
  end.setUint32(12, centralSize, true);
  end.setUint32(16, centralStart, true);
  end.setUint16(20, 0, true);
  parts.push(end.buffer);

  return new File(parts, 'markdown-folder.zip', { type: 'application/zip' });
}
