/**
 * The response letter as a page to print (features/academic-rnr/export/html.ts), read as a
 * browser reads it: what people wrote is text whatever it is, every comment is in the summary
 * and has its own place, and the papers cited are numbered as they are met.
 */
import { describe, expect, it, vi } from 'vitest';

import type { RnrEntry } from '$lib/features/academic-rnr/coverage.ts';
import { letterHtml } from '$lib/features/academic-rnr/export/html.ts';
import { letterOf, type LetterMeta } from '$lib/features/academic-rnr/export/letter.ts';
import { referencesOf } from '$lib/features/academic-rnr/references.ts';
import type { LibraryApi } from '$lib/state/library-types.ts';

const HOSTILE = `</p></title></style><script>alert(1)</script><img src=x onerror="a()"> & "q" 'z'`;

const entry = (code: string, over: Partial<RnrEntry> = {}): RnrEntry => ({
  cardId: code,
  code,
  title: `Title of ${code}`,
  source: 'reviewer1',
  severity: 'major',
  stage: 'answered',
  location: 'p. 3',
  owner: undefined,
  sections: { comment: `Comment ${code}`, response: `Response ${code}`, changes: '' },
  read: true,
  ...over,
});
const META: LetterMeta = {
  journal: 'J. A & B',
  manuscriptId: 'M-1',
  manuscriptTitle: 'CEO',
  round: 1,
  opening: 'Dear Editor,\n\nThank you.',
  language: 'en',
};
const read = (html: string): Document => new DOMParser().parseFromString(html, 'text/html');
const texts = (page: ParentNode, selector: string): string[] =>
  [...page.querySelectorAll(selector)].map((one) => one.textContent.trim());

describe('the letter to print', () => {
  const entries = [
    entry('R1.1', { sections: { comment: 'a\nb', response: 'c\n\nd', changes: 'New text.' } }),
    entry('R2.1', {
      source: 'reviewer2',
      stage: undefined,
      location: '',
      sections: { comment: 'x', response: '', changes: '' },
    }),
  ];

  it('has the cover letter, the summary and each comment with its answer', () => {
    const page = read(letterHtml(letterOf(entries, META), new Map()));
    expect(page.documentElement.lang).toBe('en');
    expect(page.title).toBe('Response to Reviewers — M-1 — CEO');
    expect(texts(page, 'h2')).toEqual([
      'Cover Letter',
      'Summary of Revisions',
      'Point-by-Point Responses',
    ]);
    expect(texts(page, 'tbody td')).toEqual([
      ...['Reviewer 1', 'R1.1', 'Answered', 'p. 3'],
      ...['Reviewer 2', 'R2.1', '—', '—'],
    ]);
    for (const link of page.querySelectorAll<HTMLAnchorElement>('tbody a')) {
      const place = page.querySelector(link.getAttribute('href') ?? '');
      expect(place?.querySelector('h4')?.textContent).toContain(link.textContent);
    }
    expect(page.querySelectorAll('article')).toHaveLength(2);
    expect(page.querySelector('blockquote p')?.innerHTML).toBe('a<br>b');
    expect(texts(page, '.rnr-changes')).toEqual(['New text.']);
    expect(texts(page, '.rnr-unanswered')).toEqual(['(Response to be written.)']);
  });

  it('is in the language of the letter, and says nothing of what is not there', () => {
    const page = read(
      letterHtml(letterOf(entries, { ...META, opening: '', language: 'ko' }), new Map()),
    );
    expect(page.documentElement.lang).toBe('ko');
    expect(texts(page, 'h2')).toEqual(['수정 사항 요약', '심사의견별 답변']);
    expect(texts(page, 'tbody td')[2]).toBe('답변 완료');
  });

  it('keeps for print a comment with its answer, and asks a browser for nothing', () => {
    const html = letterHtml(letterOf(entries, META), new Map());
    const style = read(html).querySelector('style')?.textContent ?? '';
    expect(style).toMatch(/@page \{ size: A4;/);
    expect(style).toMatch(/\.rnr-item, tr, li \{ break-inside: avoid; \}/);
    expect(read(html).querySelector('meta[http-equiv]')?.getAttribute('content')).toContain(
      "default-src 'none'",
    );
    expect(html).not.toMatch(/url\(|@import|<link|src=/);
  });

  it('shows markup in any field as the text it is', () => {
    const hostile = entry(HOSTILE, {
      title: HOSTILE,
      location: HOSTILE,
      sections: { comment: HOSTILE, response: `${HOSTILE}\u0000\u0085`, changes: HOSTILE },
    });
    const meta = { ...META, journal: HOSTILE, manuscriptTitle: HOSTILE, opening: HOSTILE };
    const references = new Map([['k', HOSTILE]]);
    const cites = entry('R1.2', { sections: { comment: '[@k]', response: '', changes: '' } });
    const page = read(letterHtml(letterOf([hostile, cites], meta), references));
    expect(page.querySelectorAll('script, img, form, iframe')).toHaveLength(0);
    const attributes = [...page.querySelectorAll('*')].flatMap((one) => one.getAttributeNames());
    expect(attributes.filter((name) => name.startsWith('on'))).toEqual([]);
    expect(page.title).toContain(HOSTILE);
    for (const place of [
      'dd',
      'td',
      'h4',
      'blockquote',
      '.rnr-changes',
      'article > p',
      'ol > li',
    ]) {
      expect(texts(page, place).filter((one) => one.includes(HOSTILE))).not.toHaveLength(0);
    }
  });
});

describe('the papers a letter cites', () => {
  const cited = entry('R1.1', {
    sections: {
      comment: 'See [@Lee2025].',
      response:
        'As [@kim2026, p. 3; @lee2025] and [ @Gone, p. 9;@kim2026] show, [@KIM2026]; [ @gone ].',
      changes: '',
    },
  });
  const letter = letterOf([cited], META);
  const paper = (title: string) => ({
    title,
    authors: [{ family: title, given: 'A' }],
    year: 2026,
  });

  it('are numbered as they are met, and one that is not known stays as it was written', async () => {
    const known: Record<string, string> = { lee2025: 'Lee', kim2026: 'Kim' };
    // As the server (`parse_keys`): in any case, each once, by the spelling asked first.
    const resolveCitekeys = vi.fn((_: string, keys: readonly string[]) => {
      const folds = keys.map((key) => key.toLowerCase());
      const once = keys.filter((_key, at) => folds.indexOf(folds[at] ?? '') === at);
      const named = (key: string) => known[key.toLowerCase()];
      return Promise.resolve({
        citations: once.map((key) => ({ key, item: named(key) ? paper(named(key) ?? '') : null })),
      });
    });
    const library = () => Promise.resolve({ resolveCitekeys } as unknown as LibraryApi);
    const { signal } = new AbortController();
    const { references, unknown } = await referencesOf(letter, { library }, 'w', signal);
    expect(resolveCitekeys.mock.calls[0]?.[1]).toEqual(['Lee2025', 'kim2026', 'Gone']);
    expect(unknown).toEqual(['Gone']);
    const page = read(letterHtml(letter, references));
    expect(texts(page, 'blockquote')).toEqual(['See [1].']);
    expect(texts(page, 'article > p:not(.rnr-label)')[0]).toBe(
      'As [2, p. 3; 1] and [@Gone, p. 9; 2] show, [2]; [ @gone ].',
    );
    expect(texts(page, 'ol > li')).toEqual(['Lee, A. (2026). Lee.', 'Kim, A. (2026). Kim.']);
  });

  it('are two papers though neither has a title, an author or a year', async () => {
    const resolveCitekeys = (_: string, keys: readonly string[]) =>
      Promise.resolve({
        citations: keys.map((key) => ({ key, item: { title: '', fileName: `${key}.pdf` } })),
      });
    const library = () => Promise.resolve({ resolveCitekeys } as unknown as LibraryApi);
    const response = 'As [@one] and [@two].';
    const two = letterOf(
      [entry('R1.1', { sections: { comment: '', response, changes: '' } })],
      META,
    );
    const { signal } = new AbortController();
    const { references } = await referencesOf(two, { library }, 'w', signal);
    const page = read(letterHtml(two, references));
    expect(page.body.textContent).toContain('As [1] and [2].');
    expect(texts(page, 'ol > li')).toEqual(['one.pdf. (n.d.).', 'two.pdf. (n.d.).']);
  });

  it('are asked for fifty at a time, and not at all where none is cited', async () => {
    const resolveCitekeys = vi.fn((_: string, _keys: readonly string[]) =>
      Promise.resolve({ citations: [] }),
    );
    const library = vi.fn(() => Promise.resolve({ resolveCitekeys } as unknown as LibraryApi));
    const { signal } = new AbortController();
    await referencesOf(letterOf([entry('R1.1')], META), { library }, 'w', signal);
    expect(library).not.toHaveBeenCalled();
    const response = Array.from({ length: 51 }, (_, at) => `[@k${String(at)}]`).join(' ');
    const many = entry('R1.1', { sections: { comment: '', response, changes: '' } });
    await referencesOf(letterOf([many], META), { library }, 'w', signal);
    expect(resolveCitekeys.mock.calls.map(([, keys]) => keys.length)).toEqual([50, 1]);
  });
});
