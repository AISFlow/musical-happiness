// @vitest-environment jsdom
/**
 * The sheets to print, read as a browser reads them: what a card says is text and nothing
 * else, a quiz tells no answer before its key, and the file asks for nothing.
 */
import { describe, expect, it } from 'vitest';

import type { ExportedCard } from '$lib/logic/fsrs-export.ts';
import { studySheetHtml, type SheetMode, type StudySheet } from '$lib/logic/fsrs-study-sheet.ts';

const words = { answer: 'Answer', notes: 'Notes', quote: 'Quote', key: 'Answer key' };
const card = (over: Partial<ExportedCard> = {}): ExportedCard => ({
  kind: 'Q/A',
  cloze: false,
  front: 'River through Vienna?',
  back: 'The Danube',
  clozeIndex: 1,
  details: [],
  ...over,
});
const cloze = (front: string, over: Partial<ExportedCard> = {}) =>
  card({ kind: 'Cloze', cloze: true, front, back: '', ...over });

function sheet(mode: SheetMode, cards: ExportedCard[], over: Partial<StudySheet> = {}) {
  const html = studySheetHtml({
    mode,
    title: 'FVOCI sheet',
    lang: 'en',
    details: [['Cards', String(cards.length)]],
    cards,
    words,
    ...over,
  });
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const items = (list: string) =>
    [...doc.querySelectorAll(`${list} > li`)].map((item) => item.textContent.trim());
  return { doc, html, items, asked: items('main > ol'), key: items('.key > ol') };
}

const CAPITAL = 'Paris is the capital of {{c1::France::country}}, not of {{c2::Spain}}.';

describe('a study sheet', () => {
  it('tells each card with its answer, the blanks filled in and marked', () => {
    const { doc, asked, key } = sheet('study', [
      cloze(CAPITAL, { back: 'Since 987', quote: 'a capital', details: [['Tags', 'geo']] }),
      card(),
    ]);
    expect(asked[0]).toBe(
      'Paris is the capital of France, not of Spain.NotesSince 987Quotea capitalTags: geo',
    );
    expect(asked[1]).toBe('River through Vienna?AnswerThe Danube');
    expect([...doc.querySelectorAll('mark')].map((mark) => mark.textContent)).toEqual(['France']);
    expect(key).toEqual([]);
    expect(doc.documentElement.lang).toBe('en');
    expect(doc.title).toBe('FVOCI sheet');
  });
});

describe('a quiz sheet', () => {
  it('asks with a hint or a rule for a blank, and answers in a key of the same numbers', () => {
    const notes: Partial<ExportedCard> = {
      back: 'Since 987',
      quote: 'France it is',
      details: [['Tags', 'france']],
    };
    const { asked, key } = sheet('quiz', [
      cloze(CAPITAL, notes),
      cloze('Not {{c1::Lyon}} but {{C02::Bonn}}.', { clozeIndex: 2 }),
      cloze('{{one}} and {{c1::$\\frac{1}{2}$}} make'),
      card(),
    ]);
    expect(asked).toEqual([
      'Paris is the capital of [country], not of Spain.',
      'Not Lyon but _____.',
      '_____ and _____ make',
      'River through Vienna?',
    ]);
    expect(key).toEqual(['FranceNotesSince 987', 'Bonn', 'one / $\\frac{1}{2}$', 'The Danube']);
  });

  it('asks the cards of one text as one question, which hides what any of them hides', () => {
    const three = `${CAPITAL} {{c3::Lyon}} neither.`;
    const { asked, key, doc } = sheet('quiz', [
      cloze(three, { clozeIndex: 2, back: 'Madrid is' }),
      card(),
      cloze(three, { back: 'Since 987' }),
      cloze(three, { back: 'Since 987' }),
    ]);
    expect(asked).toEqual([
      'Paris is the capital of [country], not of _____. Lyon neither.',
      'River through Vienna?',
    ]);
    expect(key).toEqual(['France / SpainNotesMadrid is\nSince 987', 'The Danube']);
    // A hint may be longer than a line of the paper; a rule is not broken over two.
    expect(doc.querySelector('.hint')?.textContent).toBe('[country]');
    expect(doc.querySelector('style')?.textContent).toMatch(
      /^\.blank \{ white-space: nowrap; \}$/m,
    );
    expect(sheet('study', [cloze(three), cloze(three, { clozeIndex: 2 })]).asked).toHaveLength(2);
  });

  it('hides what another card asks for in a sibling whose text was reworded since', () => {
    const { asked, key } = sheet('quiz', [
      cloze(CAPITAL),
      cloze('Not {{c1::ＦＲＡＮＣＥ}} but {{c2::Spain}} has {{c3::Madrid}}.', { clozeIndex: 2 }),
    ]);
    expect(asked).toEqual([
      'Paris is the capital of [country], not of _____.',
      'Not _____ but _____ has Madrid.',
    ]);
    // The key has an answer for each blank.
    expect(key).toEqual(['France / Spain', 'ＦＲＡＮＣＥ / Spain']);
  });

  it('hides every deletion of a card whose own its text does not have', () => {
    const { asked, key } = sheet('quiz', [cloze(CAPITAL, { clozeIndex: 7 })]);
    expect(asked).toEqual(['Paris is the capital of [country], not of _____.']);
    expect(key).toEqual(['France / Spain']);
  });
});

describe('what a sheet holds', () => {
  const HOSTILE = '</p></style><script>alert(1)</script><img src=x onerror="a()">&lt;b&gt; \' "';

  it.each(['study', 'quiz'] as const)('is text alone, whatever a card says (%s)', (mode) => {
    const hostile = [
      card({ front: HOSTILE, back: HOSTILE, quote: HOSTILE, details: [[HOSTILE, HOSTILE]] }),
      cloze(`a {{c1::${HOSTILE}::${HOSTILE}}} b`, { back: HOSTILE }),
    ];
    const { doc, asked } = sheet(mode, hostile, {
      title: HOSTILE,
      lang: '" onload="a()',
      details: [[HOSTILE, HOSTILE]],
      words: { answer: HOSTILE, notes: HOSTILE, quote: HOSTILE, key: HOSTILE },
    });
    const allowed = new Set(
      'HTML HEAD META TITLE STYLE BODY HEADER H1 H2 P MAIN OL LI MARK SPAN DIV SECTION'.split(' '),
    );
    const all = [...doc.querySelectorAll('*')];
    expect(all.map((one) => one.tagName).filter((name) => !allowed.has(name))).toEqual([]);
    const attributes = new Set(all.flatMap((one) => one.getAttributeNames()));
    expect([...attributes].sort()).toEqual(
      ['charset', 'class', 'content', 'dir', 'http-equiv', 'lang', 'name'].sort(),
    );
    expect(asked[0]).toContain(HOSTILE);
  });

  it('asks for nothing, refuses scripts and requests, and leaves the paper to the printer', () => {
    const { doc, html } = sheet('quiz', [card()]);
    const policy = doc.querySelector('meta[http-equiv="Content-Security-Policy"]');
    expect(policy?.getAttribute('content')).toBe(
      "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'",
    );
    expect(html).not.toContain('://');
    expect(html).not.toContain('url(');
    const style = doc.querySelector('style')?.textContent ?? '';
    expect(style).toContain('@media print');
    expect(style).toContain('break-before: page');
    expect(style).not.toMatch(/size:\s*(?:A4|Letter)/i);
  });
});
