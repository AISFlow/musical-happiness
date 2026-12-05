/**
 * Every upload sends its file's name one way (`src/lib/api/upload-name.ts`): composed (NFC).
 * What holds of every entry point, whichever there are: a form is made by `fileForm` alone,
 * a request sends no form but its (`FileForm`, which the type checker holds to), and an
 * upload in parts is opened under `uploadName`.
 */
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import type { RequestOptions } from '../../src/lib/api/http.ts';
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
        'name: uploadName(file)',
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
