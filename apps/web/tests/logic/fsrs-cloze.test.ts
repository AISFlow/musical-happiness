import { describe, expect, it } from 'vitest';

import {
  clozeIndicesOf,
  hasClozeSyntax,
  parseClozeSegments,
  wrapSelectionAsCloze,
} from '$lib/logic/fsrs-cloze.ts';
import { formatFsrsInterval } from '$lib/logic/fsrs-format.ts';

describe('FSRS cloze parser and helpers', () => {
  it('parses numbered, hinted, and bare cloze deletions including nested LaTeX braces', () => {
    const src = 'Area is {{c1::$\\frac{1}{2}bh$::formula}} and {{c2::units}}.';
    expect(hasClozeSyntax(src)).toBe(true);
    expect(clozeIndicesOf(src)).toEqual([1, 2]);
    expect(parseClozeSegments(src, 1)).toEqual([
      { kind: 'text', text: 'Area is ' },
      {
        kind: 'cloze',
        index: 1,
        answer: '$\\frac{1}{2}bh$',
        hint: 'formula',
        active: true,
      },
      { kind: 'text', text: ' and ' },
      {
        kind: 'cloze',
        index: 2,
        answer: 'units',
        hint: undefined,
        active: false,
      },
      { kind: 'text', text: '.' },
    ]);

    expect(parseClozeSegments('Bare {{mitochondria::organelle}} test', 1)).toEqual([
      { kind: 'text', text: 'Bare ' },
      {
        kind: 'cloze',
        index: 1,
        answer: 'mitochondria',
        hint: 'organelle',
        active: true,
      },
      { kind: 'text', text: ' test' },
    ]);
  });

  it('reads the number of a deletion, and pairs its braces, as the server does', () => {
    const found = (source: string) =>
      parseClozeSegments(source, 2).map((each) =>
        each.kind === 'text' ? each.text : [each.index, each.answer, each.hint, each.active],
      );
    expect(found('Of {{C2::France}}')).toEqual(['Of ', [2, 'France', undefined, true]]);
    expect(found('{{c02::France::state}}')).toEqual([[2, 'France', 'state', true]]);
    // No deletion, and not the answer `c0` with a hint.
    expect(found('{{c0::France}}')).toEqual(['{{c0::France}}']);
    // One that is never closed, or is none, does not take the one in it along.
    expect(found('{{ a {{c2::b}}')).toEqual(['{{ a ', [2, 'b', undefined, true]]);
    expect(found('{{c99::{{c2::b}}}}')).toEqual(['{{c99::', [2, 'b', undefined, true], '}}']);
  });

  it('rejects empty or out-of-range cloze markers', () => {
    expect(hasClozeSyntax('Plain question without cloze')).toBe(false);
    expect(hasClozeSyntax('Empty {{c1::   }} deletion')).toBe(false);
    expect(hasClozeSyntax('Out of range {{c99::x}} deletion')).toBe(false);
  });

  it('wraps selected text as cloze deletion cleanly', () => {
    expect(wrapSelectionAsCloze('The capital of France is Paris.', 25, 30, 1)).toEqual({
      text: 'The capital of France is {{c1::Paris}}.',
      caret: 38,
    });
  });

  it('formats FSRS interval previews in English and Korean', () => {
    expect(formatFsrsInterval(30, 'en-US')).toBe('< 1m');
    expect(formatFsrsInterval(600, 'en-US')).toBe('10m');
    expect(formatFsrsInterval(12 * 3600, 'en-US')).toBe('12h');
    expect(formatFsrsInterval(2 * 86_400, 'en-US')).toBe('2d');
    expect(formatFsrsInterval(14 * 86_400, 'en-US')).toBe('14d');
    expect(formatFsrsInterval(60 * 86_400, 'en-US')).toBe('2mo');
    expect(formatFsrsInterval(400 * 86_400, 'en-US')).toBe('1y');

    expect(formatFsrsInterval(30, 'ko-KR')).toBe('1분 미만');
    expect(formatFsrsInterval(600, 'ko-KR')).toBe('10분');
    expect(formatFsrsInterval(12 * 3600, 'ko-KR')).toBe('12시간');
    expect(formatFsrsInterval(6 * 86_400, 'ko-KR')).toBe('6일');
    expect(formatFsrsInterval(60 * 86_400, 'ko-KR')).toBe('2개월');
    expect(formatFsrsInterval(400 * 86_400, 'ko-KR')).toBe('1년');
  });
});
