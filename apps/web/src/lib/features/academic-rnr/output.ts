/**
 * The response letter leaving the page: a `.tex`, `.docx`, `.hwpx`,
 * `.md` or `.html` file saved by the browser, or Markdown copied. They are
 * made on demand, here; nothing is uploaded.
 */
import { fileName, saveBlob } from '$lib/save.ts';

import { DOCX_TYPE, letterDocx } from './export/docx.ts';
import { letterHtml, type References } from './export/html.ts';
import { HWPX_TYPE, letterHwpx } from './export/hwpx.ts';
import { letterLatex } from './export/latex.ts';
import { letterFileStem, type Letter } from './export/letter.ts';
import { letterMarkdown } from './export/markdown.ts';

export type LetterFile = 'tex' | 'docx' | 'hwpx' | 'md' | 'html';
export const LETTER_FILES: readonly LetterFile[] = ['tex', 'docx', 'hwpx', 'md', 'html'];

const NO_REFERENCES: References = new Map();

/** The letter as a file of `kind`; only the HTML one lists `references`. */
export function letterFile(kind: LetterFile, letter: Letter, references = NO_REFERENCES): Blob {
  if (kind === 'html') return new Blob([letterHtml(letter, references)], { type: 'text/html' });
  if (kind === 'docx') return new Blob([letterDocx(letter)], { type: DOCX_TYPE });
  if (kind === 'hwpx') return new Blob([letterHwpx(letter)], { type: HWPX_TYPE });
  if (kind === 'md') return new Blob([letterMarkdown(letter)], { type: 'text/markdown' });
  return new Blob([letterLatex(letter)], { type: 'application/x-tex' });
}

/** Saves the letter as a file of `kind`; gives its name. */
export function saveLetter(kind: LetterFile, letter: Letter, references?: References): string {
  const name = fileName(letterFileStem(letter.meta), `.${kind}`, 'response-letter');
  saveBlob(letterFile(kind, letter, references), name);
  return name;
}

/** Copies `text`; false when the browser refuses. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

export { letterHtml, letterMarkdown };
