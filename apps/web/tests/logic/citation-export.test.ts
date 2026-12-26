/**
 * A paper as BibTeX, as a reference of APA and as `[@key]`. The BibTeX and the keys are
 * held to the server's own cases (`crates/model/src/paper/export/tests.rs` and
 * `citekey/tests.rs`), so that both write a paper the same way.
 */
import { describe, expect, it } from 'vitest';

import {
  apaReference,
  bibtexFile,
  bibtexOf,
  citationOf,
  latex,
  type CitedPaper,
} from '$lib/logic/citation-export.ts';
import {
  citekeyOf,
  distinctCitekeys,
  generatedCitekey,
  hasCitekey,
  keyCandidate,
} from '$lib/logic/citation-export-key.ts';

const person = (family: string, given: string) => ({ family, given });

describe('the key of a paper', () => {
  it('is its family name, year and the first word that says something, as the server makes it', () => {
    const made = (paper: CitedPaper) => generatedCitekey(paper);
    expect(
      made({
        authors: [person('Kim', 'Minji'), person('Lee', 'Jun')],
        year: 2026,
        title: 'The Attention of Models',
      }),
    ).toBe('kim2026attention');
    expect(
      made({ authors: [person('Müller-Lüdenscheidt', 'Ö')], year: 1999, title: 'Über Graphen' }),
    ).toBe('mullerludenscheidt1999uber');
    expect(made({})).toBe('anonnd');
    expect(made({ authors: [person('김', '민지')], year: 2026, title: '주의 집중 메커니즘' })).toBe(
      'kim2026juui',
    );
    expect(made({ authors: [{ literal: '한국 정보 연구원' }], year: 2024, title: '보고서' })).toBe(
      'yeonguwon2024bogoseo',
    );
    expect(made({ authors: [person('王', '小明')], year: 2020, title: '深度学习' })).toBe(
      'anon2020',
    );
    expect(made({ year: -5, title: 'The of and' })).toBe('anonnd');
  });

  it('is the one the paper has where that is a key, and one made of it where it is not', () => {
    const paper = { authors: [person('Kim', 'Minji')], year: 2026, title: 'Attention' };
    expect(citekeyOf({ ...paper, citekey: 'Vaswani:2017.a' })).toBe('Vaswani:2017.a');
    for (const citekey of [null, undefined, '', 'evil}, title={x', '.edge', 'a'.repeat(101)]) {
      expect(hasCitekey({ ...paper, citekey })).toBe(false);
      expect(citationOf({ ...paper, citekey })).toBe('[@kim2026attention]');
    }
  });

  it('takes a suffix where it is taken, its case apart, and fits the bound', () => {
    expect([0, 1, 2, 25, 26, 27, 701].map((at) => keyCandidate('kim2026attention', at))).toEqual([
      'kim2026attention',
      'kim2026attention-b',
      'kim2026attention-c',
      'kim2026attention-z',
      'kim2026attention-aa',
      'kim2026attention-ab',
      'kim2026attention-zz',
    ]);
    const cut = keyCandidate(`${'a'.repeat(98)}.x`, 30);
    expect(cut.length).toBeLessThanOrEqual(100);
    expect(hasCitekey({ citekey: cut })).toBe(true);
    expect(
      distinctCitekeys([{ citekey: 'Kim2026' }, { citekey: 'kim2026' }, { citekey: 'KIM2026' }]),
    ).toEqual(['Kim2026', 'kim2026-b', 'KIM2026-c']);
  });
});

/** Whether the braces of `text` pair, counted as BibTeX counts them: one after a `\` too. */
function bracesPair(text: string): boolean {
  let depth = 0;
  for (const letter of text) {
    if (letter === '{') depth += 1;
    if (letter === '}') depth -= 1;
    if (depth < 0) return false;
  }
  return depth === 0;
}

describe('a paper as BibTeX', () => {
  it('is the entry the server writes', () => {
    expect(
      bibtexOf({
        citekey: 'kim2026attention',
        authors: [person('Kim', 'Minji'), person('Lee', 'Jun')],
        title: 'Attention Is Everything',
        venue: 'Journal of Tests',
        year: 2026,
        doi: '10.1000/xyz123',
      }),
    ).toBe(
      [
        '@article{kim2026attention,',
        '  author = {{Kim}, {Minji} and {Lee}, {Jun}},',
        '  title = {Attention Is Everything},',
        '  journal = {Journal of Tests},',
        '  year = {2026},',
        '  doi = {10.1000/xyz123},',
        '}',
      ].join('\n'),
    );
    expect(bibtexOf({ citekey: 'a', title: '한글\n\t제목' })).toBe(
      '@misc{a,\n  title = {한글 제목},\n}',
    );
  });

  it("has LaTeX's special characters escaped", () => {
    expect(latex(String.raw`50% of {x} & $y_z #1 \cite{evil} ^~<>`)).toBe(
      String.raw`50\% of \textbraceleft{}x\textbraceright{} \& \$y\_z \#1 \textbackslash{}cite\textbraceleft{}evil\textbraceright{} \textasciicircum{}\textasciitilde{}\textless{}\textgreater{}`,
    );
  });

  it('lets no value out of its field', () => {
    const hostile = '}, title = {owned}, x = {\\input{/etc/passwd}% \n@misc{evil,';
    const written = bibtexOf({
      citekey: hostile,
      authors: [person(hostile, 'and Jr. {x'), { literal: 'Smith and Sons, Inc.' }],
      title: hostile,
      venue: hostile,
      doi: '10.1000/a_b{c}%d #e\\f',
    });
    expect(bracesPair(written)).toBe(true);
    expect(written.match(/^@/gm)).toHaveLength(1);
    expect(written).not.toContain('\\input');
    expect(written).toContain('doi = {10.1000/a_bcdef}');
    expect(written).toContain('{Smith and Sons, Inc.}');
  });

  it('is a file of several entries, no two under one key', () => {
    const paper = { authors: [person('Kim', 'Minji')], year: 2026, title: 'Attention' };
    const file = bibtexFile([paper, { ...paper, citekey: 'KIM2026attention' }]);
    expect(file.match(/^@misc\{.*$/gm)).toEqual([
      '@misc{kim2026attention,',
      '@misc{KIM2026attention-b,',
    ]);
    expect(bibtexFile([])).toBe('');
  });
});

describe('a paper as a reference of APA', () => {
  const kim = person('Kim', 'Minji');

  it('names who, when, what, where and the address of the DOI', () => {
    expect(
      apaReference({
        authors: [kim, person('Lee', 'Jun Ho')],
        year: 2026,
        title: 'Attention is everything',
        venue: 'Journal of Tests',
        doi: '10.1000/xyz123',
      }),
    ).toBe(
      'Kim, M., & Lee, J. H. (2026). Attention is everything. Journal of Tests. https://doi.org/10.1000/xyz123',
    );
  });

  it('writes initials with their hyphens, and those that are initials already', () => {
    const named = (given: string) => apaReference({ authors: [person('Roy', given)], year: 2020 });
    expect(named('Jean-Paul Émile')).toBe('Roy, J.-P. É. (2020).');
    expect(named('J.-P. Q.')).toBe('Roy, J.-P. Q. (2020).');
    expect(named('J.K.')).toBe('Roy, J. K. (2020).');
    expect(named('"—"')).toBe('Roy. (2020).');
  });

  it('puts the title first without an author, and n.d. without a year', () => {
    expect(apaReference({ title: 'Is it so?', venue: 'Notes' })).toBe('Is it so? (n.d.). Notes.');
    expect(apaReference({ authors: [{ literal: 'World Health Organization' }], title: 'T' })).toBe(
      'World Health Organization. (n.d.). T.',
    );
  });

  it('writes Korean names whole, without an ampersand', () => {
    expect(
      apaReference({
        authors: [person('김', '민지'), person('이', '준')],
        year: 2026,
        title: '주의 집중',
        venue: '한국정보과학회',
      }),
    ).toBe('김민지, 이준 (2026). 주의 집중. 한국정보과학회.');
    expect(apaReference({ authors: [person('김', '민지'), kim], year: 2026 })).toBe(
      '김민지, & Kim, M. (2026).',
    );
  });

  it('names the first 19 authors and the last of more than 20', () => {
    const authors = Array.from({ length: 21 }, (_, at) => person(`A${String(at + 1)}`, 'B'));
    const twenty = apaReference({ authors: authors.slice(0, 20), year: 2026 });
    expect(twenty).toContain('A19, B., & A20, B. (2026)');
    const more = apaReference({ authors, year: 2026 });
    expect(more).toContain('A19, B., . . . A21, B. (2026)');
    expect(more).not.toContain('A20');
  });

  it('reads a DOI however it is written, and keeps its address whole', () => {
    const address = (doi: string) =>
      apaReference({ title: 'T', year: 2026, doi }).split(' ').at(-1);
    for (const doi of [
      '10.1/a',
      'doi: 10.1/a',
      'https://doi.org/10.1/a',
      'http://dx.doi.org/10.1/a',
    ]) {
      expect(address(doi)).toBe('https://doi.org/10.1/a');
    }
    expect(address('10.1002/(SICI)1097<1::AID#2>3.0;2-%')).toBe(
      'https://doi.org/10.1002/(SICI)1097%3C1::AID%232%3E3.0;2-%25',
    );
  });
});
