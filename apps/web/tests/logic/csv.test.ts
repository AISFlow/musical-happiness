/**
 * What a spreadsheet would run as a formula, as the export guards it: the cells
 * of the shared vectors (`contracts/csv-vectors.json`), which the server's
 * `board.csv` (`fvoci_model::csv_cell`) gives too, byte for byte.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { CSV_BOM, csvBlob, csvCell, csvText, ensureCsvBom, guardedText } from '$lib/logic/csv.ts';

const CONTRACTS = path.resolve(import.meta.dirname, '../../../../contracts');

interface CsvVector {
  readonly note: string;
  readonly text: string;
  readonly cell: string;
}

const vectors = (
  JSON.parse(readFileSync(path.join(CONTRACTS, 'csv-vectors.json'), 'utf8')) as {
    cases: CsvVector[];
  }
).cases;

describe('a CSV cell a spreadsheet would read as a formula', () => {
  it('is found in the shared vectors', () => {
    expect(vectors.length).toBeGreaterThanOrEqual(40);
  });

  it.each(vectors)('$note: $text', ({ text, cell }) => {
    expect(guardedText(text)).toBe(cell);
  });

  it('is quoted after it is guarded', () => {
    expect(csvCell('=1+"1"')).toBe(`"'=1+""1"""`);
    expect(csvCell('plain')).toBe('"plain"');
    expect(csvCell('')).toBe('');
    expect(csvCell(-5)).toBe('-5');
  });

  it('prepends raw UTF-8 BOM bytes (EF BB BF) on CSV text and blobs with Korean Hangul', async () => {
    const csv = csvText([
      ['제목', '상태'],
      ['분기 회의록', '=HYPERLINK("https://evil.test")'],
    ]);
    expect(csv.startsWith(CSV_BOM)).toBe(true);
    expect(ensureCsvBom(csv)).toBe(csv);
    expect(ensureCsvBom('제목,상태\r\n')).toBe(`${CSV_BOM}제목,상태\r\n`);

    const blob = csvBlob(csv);
    expect(blob.type).toBe('text/csv;charset=utf-8');
    const bytes = new Uint8Array(await blob.arrayBuffer());
    expect([...bytes.slice(0, 3)]).toEqual([0xef, 0xbb, 0xbf]);
    const decoded = new TextDecoder('utf-8', { ignoreBOM: true }).decode(bytes.slice(3));
    expect(decoded).toBe(
      '"제목","상태"\r\n"분기 회의록","\'=HYPERLINK(""https://evil.test"")"\r\n',
    );

    // A raw CSV string without BOM also gets the exact EF BB BF prefix once in csvBlob.
    const rawBlobBytes = new Uint8Array(await csvBlob('"한글"\r\n').arrayBuffer());
    expect([...rawBlobBytes.slice(0, 3)]).toEqual([0xef, 0xbb, 0xbf]);
    expect([...rawBlobBytes.slice(3, 6)]).not.toEqual([0xef, 0xbb, 0xbf]);
  });
});
