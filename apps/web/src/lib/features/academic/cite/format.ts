/**
 * References formatted in two styles, as runs of text some of which are
 * italic (`Segment`), and the citations in the text that point at them.
 *
 * - APA 7th: "Kim, C., & Lee, Y. (2025). Title. *Journal*, *12*(3), 45–67.
 *   https://doi.org/…", cited "(Kim & Lee, 2025)", "(Kim et al., 2025)".
 *   Korean sources keep their authors' full names, comma-separated:
 *   "김철수, 이영희 (2025)", cited "(김철수, 이영희, 2025)", "(김철수 외, 2025)".
 * - KCI (Korean business and accounting journals, Korean and English sources
 *   mixed): "김철수, 이영희(2025), "제목," 경영학연구, 54(2), 123-145." and
 *   "Kim, C. and Y. Lee(2025), "Title," *Journal*, 63(1), 1-40.", cited
 *   "김철수·이영희(2025)", "김철수 외(2025)", "Kim and Lee(2025)".
 *
 * In both lists Korean sources come first, in Korean order, then the rest
 * alphabetically; one author's works of one year are told apart by letters
 * (2025a, 2025b), in the list and in the citations alike.
 */
import { fullName, hasHangul, isKorean, type Person, type Reference } from './reference.ts';
import { referenceSegments, type CitationStyle, type Segment } from './styles.ts';

export type { CitationStyle, Segment };

/** The family name, or the whole of a literal name. */
const familyOf = (person: Person): string =>
  person.literal ? person.family : person.family || fullName(person);

/** Whether a person's name is written in Hangul. */
export const isHangulName = (person: Person): boolean => hasHangul(person.family);

/** What a reference is sorted by: its first author, family name first (or its title), year, title. */
function sortKey(reference: Reference): string {
  const first = reference.authors[0];
  const name = first ? `${first.family} ${first.given}` : reference.title;
  return [name, reference.year, reference.title].join('\u0000');
}

/** Korean sources first in Korean order, then the others alphabetically. */
export function sortReferences(references: readonly Reference[]): Reference[] {
  return [...references].sort((a, b) => {
    const korean = Number(isKorean(b)) - Number(isKorean(a));
    if (korean !== 0) return korean;
    return sortKey(a).localeCompare(sortKey(b), isKorean(a) ? 'ko' : 'en');
  });
}

/** The year each reference is printed with: a letter added where one author list has two works of a year. */
export function yearLabels(references: readonly Reference[]): Map<string, string> {
  const groups = new Map<string, Reference[]>();
  for (const reference of sortReferences(references)) {
    const signature = `${reference.authors.map(fullName).join('|')}\u0000${reference.year}`;
    groups.set(signature, [...(groups.get(signature) ?? []), reference]);
  }
  const labels = new Map<string, string>();
  for (const group of groups.values()) {
    group.forEach((reference, index) => {
      const suffix =
        group.length > 1 && reference.year ? String.fromCharCode(97 + (index % 26)) : '';
      labels.set(reference.key, `${reference.year}${suffix}`);
    });
  }
  return labels;
}

/** The authors of one citation in the text. */
function citedAuthors(reference: Reference, style: CitationStyle): string {
  const people = reference.authors;
  const korean = people[0] !== undefined && isHangulName(people[0]);
  const name = (person: Person) => (korean ? fullName(person) : familyOf(person));
  const lead = people[0];
  if (!lead) return `"${reference.title}"`;
  if (people.length >= 3) return `${name(lead)}${korean ? ' 외' : ' et al.'}`;
  const [first, second] = people.map(name);
  if (!second) return first ?? '';
  if (korean) return style === 'kci' ? `${first}·${second}` : `${first}, ${second}`;
  return style === 'kci' ? `${first} and ${second}` : `${first} & ${second}`;
}

/** The citation in the text of `references`, in the order given. */
export function inlineCitation(
  references: readonly Reference[],
  style: CitationStyle,
  labels: Map<string, string>,
): string {
  if (references.length === 0) return '';
  const year = (reference: Reference) => labels.get(reference.key) || reference.year || 'n.d.';
  if (style === 'apa') {
    return `(${references.map((each) => `${citedAuthors(each, style)}, ${year(each)}`).join('; ')})`;
  }
  return references.map((each) => `${citedAuthors(each, style)}(${year(each)})`).join(', ');
}

/** The reference list of `references` in `style`, sorted, one entry each. */
export function bibliography(references: readonly Reference[], style: CitationStyle): Segment[][] {
  const labels = yearLabels(references);
  return sortReferences(references).map((reference) =>
    referenceSegments(reference, style, labels.get(reference.key) ?? reference.year),
  );
}

/** Segments as plain text. */
export const plainText = (segments: readonly Segment[]): string =>
  segments.map((each) => each.text).join('');

/** Segments as Markdown: italics in asterisks, markup escaped. */
export function segmentsMarkdown(segments: readonly Segment[]): string {
  return segments
    .map((each) => {
      const text = each.text.replace(/[\\`*_[\]<>~#|]/g, (char) => `\\${char}`);
      return each.italic && text.trim() ? `*${text}*` : text;
    })
    .join('');
}
