/**
 * A paper as it is cited outside FVOCI: an entry of BibTeX, a reference in the style of
 * APA (7th edition), and the mark a page cites it by (`[@key]`).
 *
 * The BibTeX is the server's (`write_bibtex` in `crates/model/src/paper/export.rs`), so
 * that a file of the papers a filter leaves reads as one of the whole library does, but for
 * two things a file ordered by its reader needs: which of two papers with one key keeps it
 * does not depend on the order ({@link distinctCitekeys}), and a DOI is never cut short
 * ({@link canonicalDoi}). Each of LaTeX's special characters is escaped, a brace as a command
 * whose own braces pair: BibTeX finds where a value ends by counting braces, a `\}` too.
 */
import {
  citekeyOf,
  distinctCitekeys,
  type KeyedPaper,
  type LibraryPaper,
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

/**
 * The DOI itself, however it is written: `10.…`, `doi:10.…`, or the address it resolves at.
 * Its escapes (`%28`) are an address's: an import keeps them where it takes the address off.
 */
export function canonicalDoi(doi: string | null | undefined): string {
  const written = oneLine(doi).replace(/[\s\p{Cs}]/gu, '');
  const address = /^https?:\/\/(?:dx\.|www\.)?doi\.org\/([^?#]*)/i.exec(written)?.[1];
  const bare = address ?? written.replace(/^doi:/i, '');
  try {
    return decodeURIComponent(bare).replace(/[\s\p{Cc}]/gu, '');
  } catch {
    // dropped: text with a stray `%` escapes nothing, and is the DOI as it is
    return bare;
  }
}

/**
 * `doi` as a value of BibTeX, which styles print and link as it is. What LaTeX or BibTeX
 * would trip over is escaped as in an address, so that the link leads where the DOI does.
 */
const bibtexDoi = (doi: string): string =>
  doi.replace(/[{}\\%#]/g, (mark) => `\\${encodeURIComponent(mark)}`);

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
    ['doi', bibtexDoi(canonicalDoi(paper.doi))],
  ];
  return [
    `@${venue ? 'article' : 'misc'}{${key},`,
    ...values.filter(([, value]) => value !== '').map(([name, value]) => `  ${name} = {${value}},`),
    '}',
  ].join('\n');
}

const paperId = (paper: LibraryPaper): string =>
  `${paper.ownerId}\0${paper.libraryId}\0${paper.itemKey}`;

/**
 * `papers` as a BibTeX file, in their order, no two under one key. Keys are assigned over
 * `all` as well, so a filtered export keeps the keys the whole workspace gives each paper.
 * Undefined where a paper has no free key left.
 */
export function bibtexFile(
  papers: readonly (CitedPaper & LibraryPaper)[],
  all: readonly LibraryPaper[] = papers,
): string | undefined {
  if (papers.length === 0) return '';
  const pool = new Map<string, LibraryPaper>();
  for (const paper of all) pool.set(paperId(paper), paper);
  for (const paper of papers) {
    const id = paperId(paper);
    if (!pool.has(id)) pool.set(id, paper);
  }
  const byId = new Map<string, string>();
  for (const [paper, key] of distinctCitekeys([...pool.values()])) {
    byId.set(paperId(paper), key);
  }
  const entries: string[] = [];
  for (const paper of papers) {
    const key = byId.get(paperId(paper));
    if (key === undefined) return undefined;
    entries.push(`${bibtexEntry(paper, key)}\n\n`);
  }
  return entries.join('');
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

/** The address `doi` resolves at. */
export const doiAddress = (doi: string): string =>
  doi && `https://doi.org/${encodeURI(doi).replace(/[?#]/g, encodeURIComponent)}`;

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
    doiAddress(canonicalDoi(paper.doi)),
  ]
    .filter((part) => part !== '')
    .join(' ');
}
