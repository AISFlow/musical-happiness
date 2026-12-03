import { describe, expect, it } from 'vitest';

import { examine } from '$lib/file-viewer/formats.ts';
import { zipEntries } from '$lib/file-viewer/zip-directory.ts';
import {
  blockSplices,
  editedParts,
  openPackage,
  savePackage,
  type StudioPackage,
} from '$lib/features/document-studio/studio-package.ts';
import { decodeText, escapeText, readXml } from '$lib/features/document-studio/studio-xml.ts';
import { openArchive, readPart } from '$lib/features/document-studio/studio-zip.ts';
import { storedZip } from '$lib/logic/zip-store.ts';

import { hangulDocument, wordDocument, wordDocumentOf } from '../../support/studio-files.ts';

async function opened(bytes: Uint8Array): Promise<StudioPackage> {
  const document = await openPackage(bytes);
  if (!document) throw new Error('not opened');
  return document;
}

const texts = (document: StudioPackage): string[] => document.blocks.map((block) => block.text);
const indexOf = (document: StudioPackage, text: string): number =>
  document.blocks.findIndex((block) => block.text === text);

describe('studio-xml', () => {
  it('reads offsets, entities and namespaces, and refuses a document type', () => {
    const xml = '<a:x xmlns:a="urn:a"><a:y k="1 &amp; 2">x &lt; y</a:y><b/></a:x>';
    const root = readXml(xml);
    expect(root?.ns).toBe('urn:a');
    const y = root?.children[0];
    if (y?.type !== 'element') throw new Error('no y');
    expect(y.attributes.get('k')).toBe('1 & 2');
    expect(decodeText(xml.slice(y.openEnd, y.closeStart))).toBe('x < y');
    expect(readXml('<!DOCTYPE x [<!ENTITY e "e">]><x>&e;</x>')).toBeUndefined();
    expect(readXml('<x><y></x>')).toBeUndefined();
    expect(escapeText('a<b&c>')).toBe('a&lt;b&amp;c&gt;');
  });
});

describe('a Word document in the studio', () => {
  it('reads headings, runs, table cells, and locks a paragraph with a tab', async () => {
    const document = await opened(wordDocument());
    expect(document.format).toBe('docx');
    expect(texts(document)).toEqual([
      'Studio report',
      'Hello world',
      'A1',
      'B1',
      'A2 & more',
      '',
      'Beforeafter tab',
      'Second part',
      '',
    ]);
    expect(document.blocks.map((block) => block.level)).toEqual([1, 0, 0, 0, 0, 0, 0, 2, 0]);
    expect(document.blocks[4]?.cell).toMatchObject({ row: 1, column: 0 });
    expect(document.blocks[3]?.cell).toMatchObject({ row: 0, column: 1 });
    expect(document.blocks[1]?.locked).toBe(false);
    expect(document.blocks[6]?.locked).toBe(true);
  });

  it('writes an edit into the runs it touches, keeping the others and their formatting', async () => {
    const document = await opened(wordDocument());
    const edits = new Map([
      [indexOf(document, 'Hello world'), 'Hello brave new world'],
      [indexOf(document, 'A2 & more'), 'A2 < B2'],
      [5, 'filled cell'],
      [8, ' spaced '],
      // Locked: left as it was.
      [6, 'changed anyway'],
    ]);
    const bytes = await savePackage(document, edits);
    if (!bytes) throw new Error('not saved');
    expect(examine(bytes)).toEqual({ kind: 'format', format: 'docx' });
    const again = await opened(bytes);
    expect(texts(again)).toEqual([
      'Studio report',
      'Hello brave new world',
      'A1',
      'B1',
      'A2 < B2',
      'filled cell',
      'Beforeafter tab',
      'Second part',
      ' spaced ',
    ]);
    const xml = again.parts.get('word/document.xml')?.xml ?? '';
    expect(xml).toContain('<w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Hello brave new </w:t>');
    expect(xml).toContain('<w:t>world</w:t>');
    expect(xml).toContain('A2 &lt; B2');
    expect(xml).toContain('<w:r><w:t xml:space="preserve"> spaced </w:t></w:r></w:p>');
    // A part no edit touched is copied as it was.
    const before = await readPart(document.archive, 'word/styles.xml');
    const after = await readPart(again.archive, 'word/styles.xml');
    expect(after).toEqual(before);
  });

  it('changes nothing for no edit, and deletes across runs', async () => {
    const document = await opened(wordDocument());
    expect(editedParts(document, new Map()).size).toBe(0);
    const index = indexOf(document, 'Hello world');
    const block = document.blocks[index];
    if (!block) throw new Error('no block');
    expect(blockSplices(block, 'Hello world', 'docx')).toEqual([]);
    const bytes = await savePackage(document, new Map([[index, 'Help']]));
    expect(texts(await opened(bytes ?? new Uint8Array()))[index]).toBe('Help');
  });
});

describe('a Word document edited at its edges', () => {
  /** The saved document.xml, checked to parse, and the text of the paragraph edited read again. */
  async function savedAs(paragraphs: string, edit: string): Promise<{ xml: string; text: string }> {
    const document = await opened(wordDocumentOf(paragraphs));
    const bytes = await savePackage(document, new Map([[0, edit]]));
    if (!bytes) throw new Error('not saved');
    const again = await opened(bytes);
    const xml = again.parts.get('word/document.xml')?.xml ?? '';
    const parsed = new DOMParser().parseFromString(xml, 'application/xml');
    expect(parsed.getElementsByTagName('parsererror')).toHaveLength(0);
    return { xml, text: again.blocks[0]?.text ?? '' };
  }

  it('writes over an xml:space that says otherwise, never a second one', async () => {
    const { xml, text } = await savedAs(
      '<w:p><w:r><w:t xml:space="default">Hello</w:t></w:r></w:p>',
      ' Hello',
    );
    expect(text).toBe(' Hello');
    expect(xml).toContain('<w:t xml:space="preserve"> Hello</w:t>');
    expect(xml.match(/xml:space=/g)).toHaveLength(1);
  });

  it('keeps a character of two code units whole across runs', async () => {
    const { text } = await savedAs(
      '<w:p><w:r><w:t>A</w:t></w:r><w:r><w:t>😀</w:t></w:r></w:p>',
      'B🈀',
    );
    expect(text).toBe('B🈀');
    const again = await savedAs(
      '<w:p><w:r><w:t>😀</w:t></w:r><w:r><w:t>z</w:t></w:r></w:p>',
      '😃z',
    );
    expect(again.text).toBe('😃z');
  });
});

describe('a Hangul document in the studio', () => {
  it('reads the outline heading, cells, and keeps the table and tab paragraphs apart', async () => {
    const document = await opened(hangulDocument());
    expect(document.format).toBe('hwpx');
    expect(texts(document)).toEqual(['보고서 제목', '굵은 본문', '칸 하나', '칸 둘', '탭뒤', '']);
    expect(document.blocks[0]?.level).toBe(1);
    expect(document.blocks[3]?.cell).toMatchObject({ row: 0, column: 1 });
    expect(document.blocks[4]?.locked).toBe(true);
  });

  it('saves edits, drops the stale line layout, and keeps mimetype first and stored', async () => {
    const document = await opened(hangulDocument());
    const bytes = await savePackage(
      document,
      new Map([
        [0, '새 제목'],
        [2, '바뀐 칸'],
        [5, '빈 문단에 쓴 글'],
      ]),
    );
    if (!bytes) throw new Error('not saved');
    expect(examine(bytes)).toEqual({ kind: 'format', format: 'hwpx' });
    const entries = zipEntries(bytes) ?? [];
    expect(entries[0]).toMatchObject({ name: 'mimetype', method: 0 });
    const again = await opened(bytes);
    expect(texts(again)).toEqual([
      '새 제목',
      '굵은 본문',
      '바뀐 칸',
      '칸 둘',
      '탭뒤',
      '빈 문단에 쓴 글',
    ]);
    const xml = again.parts.get('Contents/section0.xml')?.xml ?? '';
    expect(xml).toContain('<hp:run charPrIDRef="0"><hp:t>빈 문단에 쓴 글</hp:t></hp:run></hp:p>');
    // The edited heading lost its layout; the paragraph not edited kept its own.
    expect(xml).toMatch(/<hp:t>새 제목<\/hp:t><\/hp:run><\/hp:p>/);
    expect(xml).toMatch(/<hp:t>본문<\/hp:t><\/hp:run><hp:linesegarray>/);
  });

  it('refuses an archive that is no document of the two, or that is encrypted', async () => {
    const plain = storedZip([{ name: 'a.txt', bytes: new TextEncoder().encode('x') }]);
    expect(await openPackage(plain)).toBeUndefined();
    const locked = wordDocument();
    const view = new DataView(locked.buffer);
    // Bit 0 of the flags of the first part, in the central directory (whose offset the end record
    // has, 6 bytes from the end): encrypted.
    view.setUint16(view.getUint32(locked.byteLength - 6, true) + 8, 1, true);
    expect(openArchive(locked)).toBeUndefined();
  });
});
