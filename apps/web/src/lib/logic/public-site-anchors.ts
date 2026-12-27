/**
 * The addresses of the sections of a published page: what each of its headings is called
 * after the `#`, the link to one, and which one an address asks for.
 */

/** The most letters of a heading in its name; an address is still read and pasted whole. */
const SLUG_LETTERS = 64;
/** What a heading without a letter or a digit is called. */
const UNNAMED = 'section';

/** A heading as an address names it: its letters and digits in any script, in lower case, joined by `-`. */
function slugOf(text: string): string {
  const words =
    text
      .normalize('NFC')
      .toLowerCase()
      // A letter in lower case may be one that its capital had to be written with a mark for.
      .normalize('NFC')
      .match(/[\p{L}\p{N}\p{M}_]+/gu) ?? [];
  return Array.from(words.join('-')).slice(0, SLUG_LETTERS).join('').replace(/-$/, '') || UNNAMED;
}

/**
 * What each heading of a page is called, in their order: no two alike, the second of the
 * same words `-2` and so on. The same headings are always called the same.
 */
export function headingSlugs(texts: readonly string[]): string[] {
  const taken = new Set<string>();
  const counted = new Map<string, number>();
  return texts.map((text) => {
    const slug = slugOf(text);
    let count = counted.get(slug) ?? 1;
    let unique = count === 1 ? slug : `${slug}-${count}`;
    while (taken.has(unique)) {
      count += 1;
      unique = `${slug}-${count}`;
    }
    counted.set(slug, count);
    taken.add(unique);
    return unique;
  });
}

/** The link to the section `slug` of the page at `place`, without the query and the `#` it has now. */
export function sectionLink(place: Pick<Location, 'origin' | 'pathname'>, slug: string): string {
  return `${place.origin}${place.pathname}#${encodeURIComponent(slug)}`;
}

/** The section a `location.hash` asks for; none where there is none, or it is no text. */
export function sectionAsked(hash: string): string | undefined {
  try {
    return decodeURIComponent(hash.replace(/^#/, '')).normalize('NFC') || undefined;
  } catch {
    // A `%` that begins no character: an address somebody mistyped names no section.
    return undefined;
  }
}
