/**
 * A paper as it is cited outside FVOCI: an entry of BibTeX, a reference in the style of
 * APA (7th edition), and the mark a page cites it by (`[@key]`).
 *
 * The BibTeX is the server's (`write_bibtex` in `crates/model/src/paper/export.rs`), so
 * that a file of the papers a filter leaves reads as one of the whole library does. Each
 * of LaTeX's special characters is escaped, a brace as a command whose own braces pair:
 * BibTeX finds where a value ends by counting braces, a `\}` too.
 */
import {
  citekeyOf,
  distinctCitekeys,
  type KeyedPaper,
  type PaperAuthor,
} from './citation-export-key.ts';

export interface CitedPaper extends KeyedPaper {
  readonly venue?: string | null | undefined;
  readonly doi?: string | null | undefined;
}

/** The most characters of one value: far past any title. */
const VALUE_MAX = 2000;

/** `text` composed and on one line, a run of spaces and control characters one space. */
const oneLine = (text: string | null | undefined): string =>
  Array.from((text ?? '').normalize('NFC'))
    .slice(0, VALUE_MAX)
    .join('')
    .replace(/[\s\p{Cc}]+/gu, ' ')
    .trim();

const LATEX: Readonly<Record<string, string>> = {
  '\\': '\\textbackslash{}',
  '{': '\\textbraceleft{}',
  '}': '\\textbraceright{}',
  '^': '\\textasciicircum{}',
  '~': '\\textasciitilde{}',
  '<': '\\textless{}',
  '>': '\\textgreater{}',
};

/** `text` with what LaTeX reads as a command written so that it reads as itself. */
export const latex = (text: string): string =>
  text.replace(/[\\{}^~<>$&#_%]/g, (letter) => LATEX[letter] ?? `\\${letter}`);

/** One author as BibTeX reads a name, each part braced: a comma or an `and` in it stays in it. */
function bibtexName(author: PaperAuthor): string {
  const [family, given, literal] = [author.family, author.given, author.literal].map(oneLine);
  if (family && given) return `{${latex(family)}}, {${latex(given)}}`;
  const name = family || given || literal;
  return name ? `{${latex(name)}}` : '';
}

const isYear = (year: number | null | undefined): year is number =>
  typeof year === 'number' && year >= 0 && year <= 9999;

function bibtexEntry(paper: CitedPaper, key: string): string {
  const venue = oneLine(paper.venue);
  const authors = (paper.authors ?? []).map(bibtexName).filter((name) => name !== '');
  const values = [
    ['author', authors.join(' and ')],
    ['title', latex(oneLine(paper.title))],
    ['journal', latex(venue)],
    ['year', isYear(paper.year) ? String(paper.year) : ''],
    // A style prints a DOI as it is: what LaTeX or BibTeX would trip over is left out.
    ['doi', oneLine(paper.doi).replace(/[{}\\%#\s]/g, '')],
  ];
  return [
    `@${venue ? 'article' : 'misc'}{${key},`,
    ...values.filter(([, value]) => value !== '').map(([name, value]) => `  ${name} = {${value}},`),
    '}',
  ].join('\n');
}

/** `papers` as a BibTeX file, in their order, no two under one key. */
export function bibtexFile(papers: readonly CitedPaper[]): string {
  const keys = distinctCitekeys(papers);
  return papers.map((paper, at) => `${bibtexEntry(paper, keys[at] ?? '')}\n\n`).join('');
}

/** `paper` as one entry of BibTeX. */
export const bibtexOf = (paper: CitedPaper): string => bibtexEntry(paper, citekeyOf(paper));

/** The mark that cites `paper` in a text: `[@key]`. */
export const citationOf = (paper: KeyedPaper): string => `[@${citekeyOf(paper)}]`;

/* ------------------------------------------------------------------ APA */

/** The most authors a reference names; of more, the first 19 and the last. */
const AUTHORS_MAX = 20;

/** The scripts whose names are written whole, family name first, never as initials. */
const WHOLE_NAMES = /[\p{sc=Hangul}\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}]/u;

/** `Jean-Paul Q.` as `J.-P. Q.` */
const initials = (given: string): string =>
  given
    .replace(/\.\s*-/g, '-')
    .split(/[\s.]+/)
    .map((name) =>
      name
        .split('-')
        .flatMap((part) => /\p{L}\p{M}*/u.exec(part)?.[0] ?? [])
        .map((first) => `${first.toUpperCase()}.`)
        .join('-'),
    )
    .filter((name) => name !== '')
    .join(' ');

function apaName(author: PaperAuthor): string {
  const [family, given, literal] = [author.family, author.given, author.literal].map(oneLine);
  if (!family || !given) return family || given || literal || '';
  if (WHOLE_NAMES.test(family)) return family + given;
  const short = initials(given);
  return short ? `${family}, ${short}` : family;
}

const sentence = (text: string): string => (/[.!?。！？…]$/u.test(text) ? text : `${text}.`);

/**
 * The authors of a reference: `Kim, M., & Lee, J.` Names of Korean, Chinese or Japanese
 * alone are parted by commas and take no `&` and no period, as Korean references write them.
 */
function apaAuthors(authors: readonly PaperAuthor[]): string {
  const names = authors.map(apaName).filter((name) => name !== '');
  const last = names.at(-1);
  if (last === undefined) return '';
  const whole = names.every((name) => WHOLE_NAMES.test(name));
  if (names.length > AUTHORS_MAX) {
    const named = `${names.slice(0, AUTHORS_MAX - 1).join(', ')}, . . . ${last}`;
    return whole ? named : sentence(named);
  }
  if (whole) return names.join(', ');
  return sentence(names.length === 1 ? last : `${names.slice(0, -1).join(', ')}, & ${last}`);
}

/** The address of a DOI, however it is written (`doi:10.…`, `https://dx.doi.org/10.…`). */
function doiAddress(doi: string | null | undefined): string {
  const bare = oneLine(doi)
    .replace(/^(?:https?:\/\/(?:dx\.)?doi\.org\/|doi:)/i, '')
    .replace(/\s/g, '');
  if (bare === '') return '';
  return `https://doi.org/${encodeURI(bare).replace(/[?#]/g, encodeURIComponent)}`;
}

/**
 * `paper` as a reference of APA's 7th edition, in plain text: who, when (`n.d.` where no
 * year is known), what, where, and the DOI as an address. Without an author the title
 * comes first. The title keeps the capitals it has.
 */
export function apaReference(paper: CitedPaper): string {
  const authors = apaAuthors(paper.authors ?? []);
  const date = `(${isYear(paper.year) ? String(paper.year) : 'n.d.'}).`;
  const title = oneLine(paper.title);
  const venue = oneLine(paper.venue);
  const named = title && sentence(title);
  return [
    ...(authors ? [authors, date, named] : [named, date]),
    venue && sentence(venue),
    doiAddress(paper.doi),
  ]
    .filter((part) => part !== '')
    .join(' ');
}
