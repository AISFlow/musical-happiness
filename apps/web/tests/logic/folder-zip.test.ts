/**
 * Pure-TypeScript stored-ZIP packer for browser Markdown / Obsidian folder
 * import (`packFolderAsZip`): verifies UTF-8/NFC names, IEEE 802.3 CRC-32,
 * macOS junk filtering (`.DS_Store`, `__MACOSX`), a vault's hidden folders left
 * out before the bounds are counted, and entry count bounds.
 */
import { describe, expect, it } from 'vitest';

import { IMPORTS } from '$lib/api/contract-bounds.ts';
import {
  DEFAULT_MAX_IMPORT_BYTES,
  MAX_FOLDER_FILES,
  packFolderAsZip,
} from '$lib/features/shell/folder-zip.ts';

function fakeFile(relativePath: string, content: string): File {
  const name = relativePath.split('/').at(-1) ?? relativePath;
  const file = new File([content], name, { type: 'text/plain' });
  Object.defineProperty(file, 'webkitRelativePath', {
    value: relativePath,
    configurable: true,
  });
  return file;
}

function asFileList(files: File[]): FileList {
  const list: Record<number | string, unknown> = {
    length: files.length,
    item: (index: number) => files[index] ?? null,
    [Symbol.iterator]: () => files[Symbol.iterator](),
  };
  files.forEach((file, index) => {
    list[index] = file;
  });
  return list as unknown as FileList;
}

function parseStoredZip(bytes: Uint8Array): Map<string, string> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const decoder = new TextDecoder();
  const entries = new Map<string, string>();
  let offset = 0;
  while (offset + 4 <= bytes.byteLength && view.getUint32(offset, true) === 0x04034b50) {
    const flags = view.getUint16(offset + 6, true);
    expect(flags & 0x0800).toBe(0x0800);
    const method = view.getUint16(offset + 8, true);
    expect(method).toBe(0);
    const compSize = view.getUint32(offset + 18, true);
    const uncompSize = view.getUint32(offset + 22, true);
    expect(compSize).toBe(uncompSize);
    const nameLen = view.getUint16(offset + 26, true);
    const extraLen = view.getUint16(offset + 28, true);
    const nameStart = offset + 30;
    const dataStart = nameStart + nameLen + extraLen;
    const name = decoder.decode(bytes.subarray(nameStart, nameStart + nameLen));
    const body = decoder.decode(bytes.subarray(dataStart, dataStart + compSize));
    entries.set(name, body);
    offset = dataStart + compSize;
  }
  expect(view.getUint32(offset, true)).toBe(0x02014b50);
  expect(view.getUint32(bytes.byteLength - 22, true)).toBe(0x06054b50);
  return entries;
}

describe('packFolderAsZip', () => {
  it('packs nested UTF-8/NFD paths as NFC stored-ZIP entries and strips macOS metadata', async () => {
    const nfdKorean = '연구실/실험노트.md'.normalize('NFD');
    const files = asFileList([
      fakeFile('vault/.DS_Store', 'junk'),
      fakeFile('__MACOSX/vault/._note.md', 'junk'),
      fakeFile(`vault/${nfdKorean}`, '# 실험\n[[연결 페이지|별칭]]\n'),
      fakeFile('vault/sub/../notes/link.md', 'body'),
    ]);

    const packed = await packFolderAsZip(files);
    expect(packed).toBeInstanceOf(File);
    if (!(packed instanceof File)) return;
    expect(packed.name).toBe('markdown-folder.zip');

    const bytes = new Uint8Array(await packed.arrayBuffer());
    const entries = parseStoredZip(bytes);
    expect([...entries.keys()]).toEqual(['vault/연구실/실험노트.md', 'vault/sub/notes/link.md']);
    expect(entries.get('vault/연구실/실험노트.md')).toBe('# 실험\n[[연결 페이지|별칭]]\n');
    expect(entries.get('vault/sub/notes/link.md')).toBe('body');
  });

  it('returns empty when no usable files remain after filtering', async () => {
    const packed = await packFolderAsZip(asFileList([fakeFile('.DS_Store', 'x')]));
    expect(packed).toBe('empty');
  });

  it("leaves a vault's hidden folders and files out before it counts the bounds", async () => {
    const git = Array.from({ length: IMPORTS.maxEntries + 10 }, (_, i) =>
      fakeFile(`vault/.git/objects/${String(i)}`, 'object'),
    );
    const files = asFileList([
      ...git,
      fakeFile('vault/.obsidian/plugins/sync/data.json', '{"token":"secret"}'),
      fakeFile('vault/.trash/Old.md', 'gone'),
      fakeFile('vault/notes/.draft.md', 'hidden'),
      fakeFile('vault/Ledger.md', '# Ledger'),
      fakeFile('vault/notes/Books.md', '[[Ledger]]'),
    ]);

    const packed = await packFolderAsZip(files, 'leave-out');
    expect(packed).toBeInstanceOf(File);
    if (!(packed instanceof File)) return;
    const entries = parseStoredZip(new Uint8Array(await packed.arrayBuffer()));
    expect([...entries.keys()]).toEqual(['vault/Ledger.md', 'vault/notes/Books.md']);
  });

  it('keeps the notes of a chosen folder whose own name begins with a dot', async () => {
    const files = asFileList([
      fakeFile('.vault/Ledger.md', '# Ledger'),
      fakeFile('.vault/.obsidian/app.json', '{}'),
    ]);
    const packed = await packFolderAsZip(files, 'leave-out');
    expect(packed).toBeInstanceOf(File);
    if (!(packed instanceof File)) return;
    const entries = parseStoredZip(new Uint8Array(await packed.arrayBuffer()));
    expect([...entries.keys()]).toEqual(['.vault/Ledger.md']);
  });

  it('enforces the hard file count bound from contract-bounds', async () => {
    expect(MAX_FOLDER_FILES).toBe(IMPORTS.maxEntries);
    const many = Array.from({ length: IMPORTS.maxEntries + 1 }, (_, i) =>
      fakeFile(`dir/f${String(i)}.md`, 'x'),
    );
    const packed = await packFolderAsZip(asFileList(many));
    expect(packed).toBe('too_large');
  });

  it('enforces runtime maxImportBytes and falls back to server default when omitted', async () => {
    expect(DEFAULT_MAX_IMPORT_BYTES).toBe(256 * 1024 * 1024);
    const files = asFileList([fakeFile('dir/a.md', '1234567890')]);
    expect(await packFolderAsZip(files, 'keep', 5)).toBe('too_large');
    expect(await packFolderAsZip(files, 'keep', 10)).toBeInstanceOf(File);
  });
});
