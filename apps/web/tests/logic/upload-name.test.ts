/**
 * Every upload sends its file's name one way (`src/lib/api/upload-name.ts`): composed (NFC).
 * What holds of every entry point, whichever there are: a form is made by `fileForm` alone,
 * a request sends no form but its (`FileForm`, which the type checker holds to), and an
 * upload in parts is opened under `uploadName`.
 *
 * The name of a file is then held against the vectors the server passes too
 * (`contracts/filename-vectors.json`): the name kept of a name sent or why it is none, its
 * projection every system takes, and the name of a file written from a title. The memory
 * backend keeps names by these rules, and the page saves under them (`save.ts`). An edit kept
 * as a file of its own is named so that the server keeps its name whole (`markedName`).
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { afterEach, describe, expect, it, vi } from 'vitest';

import type { RequestOptions } from '../../src/lib/api/http.ts';
import { fileForm, uploadName } from '../../src/lib/api/upload-name.ts';
import {
  cleanFilename,
  fileName,
  fromTitle,
  markedName,
  saveBlob,
  windowsSafe,
} from '../../src/lib/save.ts';

const ROOT = path.resolve(import.meta.dirname, '../..');
const HELPER = 'src/lib/api/upload-name.ts';

/** The production sources of the web app, by their path from its root. */
function sources(): Map<string, string> {
  const found = new Map<string, string>();
  for (const entry of readdirSync(path.join(ROOT, 'src'), { recursive: true })) {
    const file = `src/${String(entry).split(path.sep).join('/')}`;
    if (!/\.(?:ts|svelte)$/.test(file) || /\.test\.ts$|\/paraglide\//.test(file)) continue;
    found.set(file, readFileSync(path.join(ROOT, file), 'utf8'));
  }
  return found;
}

/** The files of `all` that hold `text`. */
function holding(all: Map<string, string>, text: string): string[] {
  return [...all].filter(([, source]) => source.includes(text)).map(([file]) => file);
}

const decomposed = '한글 보고서: 2026?.pdf'.normalize('NFD');

describe('the name of an upload', () => {
  it('is composed', () => {
    expect(decomposed).not.toBe(decomposed.normalize('NFC'));
    const file = new File(['x'], decomposed);
    expect(uploadName(file)).toBe('한글 보고서: 2026?.pdf');
    const part = fileForm(file).get('file');
    expect(part).toBeInstanceOf(File);
    expect((part as File).name).toBe('한글 보고서: 2026?.pdf');
  });

  it('is given by the helper at every entry point', () => {
    const all = sources();
    expect(holding(all, 'new FormData'), 'a form is made by fileForm alone').toEqual([HELPER]);
    const opening = holding(all, "/uploads')");
    expect(opening.length, 'an upload in parts is opened somewhere').toBeGreaterThan(0);
    for (const file of opening) {
      expect(all.get(file), `${file} names its uploads through uploadName`).toContain(
        'filename: uploadName(file)',
      );
      expect(all.get(file), `${file} sends no name of its own`).not.toMatch(/file\.name\b/);
    }
  });

  it('is the only form a request sends', () => {
    const sent: RequestOptions = { method: 'POST', form: fileForm(new File(['x'], 'a.txt')) };
    expect(sent.form?.get('file')).toBeInstanceOf(File);
    // @ts-expect-error -- a form made otherwise is no request's: its file's name is its own
    const made: RequestOptions = { method: 'POST', form: new FormData() };
    expect(made.form).toBeInstanceOf(FormData);
  });
});

const CONTRACTS = path.resolve(ROOT, '../../contracts');

interface Case {
  sent: string;
  name: string | null;
  unfit: string | null;
  projected: string | null;
  titled: string | null;
}

const { cases } = JSON.parse(
  readFileSync(path.join(CONTRACTS, 'filename-vectors.json'), 'utf8'),
) as { cases: Case[] };

describe('the name of a file', () => {
  it('is read, projected and written from a title as the vectors say', () => {
    expect(cases.length).toBeGreaterThan(1000);
    for (const { sent, name, unfit, projected, titled } of cases) {
      const read = cleanFilename(sent);
      expect(read, JSON.stringify(sent)).toEqual(name === null ? { unfit } : { name });
      if (name !== null) expect(windowsSafe(name), JSON.stringify(sent)).toBe(projected);
      expect(fromTitle(sent) ?? null, JSON.stringify(sent)).toBe(titled);
    }
  });

  it('is saved from a title as every system takes it', () => {
    for (const [title, saved] of [
      ['NUL', '_NUL.csv'],
      ['report.', 'report..csv'],
      ['a:b?', 'a_b_.csv'],
      ['invoice\u202efdp', 'invoicefdp.csv'],
      ['\u3000', 'view.csv'],
      ['', 'view.csv'],
    ]) {
      expect(fileName(title ?? '', '.csv', 'view'), JSON.stringify(title)).toBe(saved);
    }
    const long = fileName('가'.repeat(100), '.csv', 'view');
    expect(long.endsWith('.csv')).toBe(true);
    expect(new TextEncoder().encode(long).length).toBeLessThanOrEqual(255);
  });

  it('of an edit kept apart is marked, and kept by the server as marked', () => {
    const mark = (stem: string): string => `${stem} (편집본)`;
    // What a version is told by stays at the end (the server's extension, the memory
    // backend's), so that the edit can still be one.
    expect(markedName('회의록.hwpx', mark)).toBe('회의록 (편집본).hwpx');
    expect(markedName('.hwp', mark)).toBe(' (편집본).hwp');
    expect(markedName('보고서.한글', mark)).toBe('보고서 (편집본).한글');
    expect(markedName('a.v2 final draft copy', mark)).toBe('a.v2 final draft copy (편집본)');
    expect(markedName('메모', mark)).toBe('메모 (편집본)');
    const segmenter = new Intl.Segmenter('en', { granularity: 'grapheme' });
    const graphemes = (text: string): string[] =>
      Array.from(segmenter.segment(text), ({ segment }) => segment);
    // Up to the longest name kept, in characters of 1 to 8 bytes: the stem is cut by bytes,
    // between characters as they show (a mark below a letter, a skin tone), and the mark and
    // the extension stay.
    for (const piece of ['a', '가', 'e\u0301', 'a\u0332', '😀', '👍🏽']) {
      for (let count = 1; count <= 260; count += 3) {
        const edited = cleanFilename(`${piece.repeat(count)}.hwpx`);
        if (!('name' in edited)) throw new Error(`no name: ${piece}`);
        const marked = markedName(edited.name, mark);
        expect(cleanFilename(marked), marked).toEqual({ name: marked });
        expect(marked.endsWith(' (편집본).hwpx'), marked).toBe(true);
        const stem = graphemes(marked.slice(0, -' (편집본).hwpx'.length));
        expect(stem, marked).toEqual(graphemes(edited.name).slice(0, stem.length));
      }
    }
  });

  it('is saved by the page as every system takes it, as the server offers it', () => {
    const saved: string[] = [];
    const link = { href: '', download: '', click: () => saved.push(link.download) };
    vi.stubGlobal('document', { createElement: () => link });
    vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:saved');
    for (const name of ['한글 보고서: 2026?.pdf'.normalize('NFD'), 'NUL.pdf', 'report.', ' ']) {
      saveBlob(new Blob(['x']), name);
    }
    // Blank, it is the browser's to name.
    expect(saved).toEqual(['한글 보고서_ 2026_.pdf', '_NUL.pdf', 'report', '']);
    // A name the server keeps, under the name its download offers; another, as it is written.
    saved.length = 0;
    for (const { sent } of cases) saveBlob(new Blob(['x']), sent);
    expect(saved).toEqual(
      cases.map(({ name, projected, titled }) =>
        name === null ? (titled === null ? '' : windowsSafe(titled)) : projected,
      ),
    );
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});
