/**
 * Every upload sends its file's name one way (`src/lib/api/upload-name.ts`): composed (NFC).
 * The entry points are found in the source, not listed by hand: every `FormData` and every
 * request that opens an upload in parts.
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { fileForm, uploadName } from '../../src/lib/api/upload-name.ts';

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

/** The files of `all` with a match of `pattern`, each with how many. */
function callers(all: Map<string, string>, pattern: RegExp): Record<string, number> {
  const counted: Record<string, number> = {};
  for (const [file, text] of all) {
    const count = [...text.matchAll(pattern)].length;
    if (count > 0) counted[file] = count;
  }
  return counted;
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
    expect(callers(all, /new FormData\b/g), 'a form is made by fileForm alone').toEqual({
      [HELPER]: 1,
    });
    const { [HELPER]: defined, ...forms } = callers(all, /\bfileForm\(/g);
    expect(defined, 'fileForm is defined once').toBe(1);
    expect(forms, 'the forms that carry a file').toEqual({
      'src/lib/api/spreadsheet-import.ts': 2,
      'src/lib/api/trips.ts': 1,
      'src/lib/api/wikis.ts': 1,
    });
    const sent = callers(all, /method: '[A-Z]+', form\b/g);
    expect(sent, 'the requests that send a form').toEqual({
      'src/lib/api/spreadsheet-import.ts': 3,
      'src/lib/api/trips.ts': 1,
      'src/lib/api/wikis.ts': 1,
    });
    const opening = callers(all, /\/uploads'\)/g);
    expect(opening, 'the requests that open an upload in parts').toEqual({
      'src/lib/api/upload.ts': 2,
    });
    for (const file of Object.keys(opening)) {
      expect(all.get(file), `${file} names its uploads through uploadName`).toMatch(
        /name: uploadName\(file\)/,
      );
      expect(all.get(file), `${file} sends no name of its own`).not.toMatch(/file\.name\b/);
    }
  });
});
