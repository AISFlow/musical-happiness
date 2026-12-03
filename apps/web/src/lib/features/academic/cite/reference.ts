/**
 * A bibliographic reference as the citation formatter holds it, whatever
 * file it came from (`.bib`: bibtex.ts, `.ris`: ris.ts), and the reading of
 * personal names in both scripts: "Kim, Chulsoo", "Chulsoo Kim", "김철수"
 * (the family name its first syllable, or the first two of a two-syllable
 * family name such as 남궁), "김, 철수", and "{World Bank}" kept whole.
 */

export type ReferenceType =
  'article' | 'book' | 'chapter' | 'conference' | 'thesis' | 'report' | 'web' | 'other';

export interface Person {
  family: string;
  given: string;
  /** A name kept as written: an organization. */
  literal?: boolean;
}

export interface Reference {
  /** The citation key (BibTeX's, RIS's `ID`, or one made up). */
  key: string;
  type: ReferenceType;
  authors: Person[];
  editors: Person[];
  title: string;
  /** The journal, the book a chapter is in, the proceedings. */
  container: string;
  year: string;
  volume: string;
  issue: string;
  pages: string;
  publisher: string;
  place: string;
  doi: string;
  url: string;
}

export const emptyReference = (key: string): Reference => ({
  key,
  type: 'other',
  authors: [],
  editors: [],
  title: '',
  container: '',
  year: '',
  volume: '',
  issue: '',
  pages: '',
  publisher: '',
  place: '',
  doi: '',
  url: '',
});

const HANGUL = /[\u1100-\u11ff\u3130-\u318f\uac00-\ud7af]/;

/** Whether `text` has Hangul in it. */
export const hasHangul = (text: string): boolean => HANGUL.test(text);

/** Whether a reference is a Korean-language one: its title or its first author in Hangul. */
export const isKorean = (reference: Reference): boolean =>
  hasHangul(reference.title) || hasHangul(reference.authors[0]?.family ?? '');

/** Family names of two syllables; any other Korean family name is one. */
const TWO_SYLLABLE_FAMILIES = new Set([
  '남궁',
  '제갈',
  '선우',
  '독고',
  '황보',
  '사공',
  '서문',
  '동방',
  '어금',
  '망절',
  '소봉',
]);

/** One personal name as written. */
export function parsePerson(raw: string): Person {
  const text = raw.trim().replace(/\s+/g, ' ');
  if (/^\{.*\}$/.test(text)) return { family: text.slice(1, -1).trim(), given: '', literal: true };
  const comma = text.indexOf(',');
  if (comma !== -1) {
    return { family: text.slice(0, comma).trim(), given: text.slice(comma + 1).trim() };
  }
  if (hasHangul(text) && !text.includes(' ')) {
    const size = text.length >= 3 && TWO_SYLLABLE_FAMILIES.has(text.slice(0, 2)) ? 2 : 1;
    return { family: text.slice(0, size), given: text.slice(size) };
  }
  if (hasHangul(text)) {
    // "김 철수": the family name first, as Korean writes it.
    const [family = '', ...given] = text.split(' ');
    return { family, given: given.join('') };
  }
  const words = text.split(' ');
  const family = words.pop() ?? '';
  return { family, given: words.join(' ') };
}

/** A list of names joined by " and " (BibTeX), outside braces. */
export function parsePeople(raw: string): Person[] {
  const names: string[] = [];
  let depth = 0;
  let current = '';
  const words = raw.split(/(\s+and\s+|[{}])/i);
  for (const part of words) {
    if (part === '{') depth += 1;
    if (part === '}') depth -= 1;
    if (depth === 0 && /^\s+and\s+$/i.test(part)) {
      names.push(current);
      current = '';
    } else current += part;
  }
  names.push(current);
  return names.filter((name) => name.trim() !== '').map(parsePerson);
}

/** The full name, as Korean writes it ("김철수") or as English does, family last ("Chulsoo Kim"). */
export function fullName(person: Person): string {
  if (person.literal || !person.given) return person.family;
  if (hasHangul(person.family)) return `${person.family}${person.given}`;
  return `${person.given} ${person.family}`;
}

/** The initials of the given names: "Chul-Soo Ji" → "C.-S. J.". */
export function initials(given: string): string {
  return given
    .split(/\s+/)
    .filter(Boolean)
    .map((word) =>
      word
        .split('-')
        .map((part) =>
          part.endsWith('.') && part.length <= 3 ? part : `${part.charAt(0).toUpperCase()}.`,
        )
        .join('-'),
    )
    .join(' ');
}

/** Pages with an en dash between the first and the last: "123--145" → "123–145". */
export const pageRange = (pages: string): string =>
  pages.trim().replace(/\s*-{1,2}\s*|\s*–\s*/g, '–');

/** FNV-1a's 32-bit hash of `text`, in base 36. */
function fingerprint(text: string): string {
  let hash = 0x811c9dc5;
  for (let at = 0; at < text.length; at += 1) {
    hash ^= text.charCodeAt(at);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(36);
}

/**
 * A key for a reference its file named none for (an RIS record without
 * `ID`): its first author's family name and its year, then a fingerprint of
 * what it is, so the same work read again is the same reference and two
 * works all but never share a key, whichever file or place they came from.
 */
export function madeKey(reference: Reference): string {
  const lead = (reference.authors[0]?.family ?? 'ref').replace(/\s+/g, '');
  const what = [
    reference.authors.map(fullName).join(';'),
    reference.year,
    reference.title,
    reference.container,
    reference.volume,
    reference.pages,
  ].join('\u0000');
  return `${lead}${reference.year}-${fingerprint(what.normalize('NFC').toLowerCase())}`;
}

/** A DOI as an address. */
export function doiAddress(doi: string): string {
  const bare = doi.trim().replace(/^(?:https?:\/\/(?:dx\.)?doi\.org\/|doi:\s*)/i, '');
  return bare ? `https://doi.org/${bare}` : '';
}
