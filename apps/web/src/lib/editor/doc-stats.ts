/**
 * What a body is made of, in numbers, and its headings: for the line under
 * the editor (DocInfo.svelte). Read from the editor's document as it is, not
 * from what is drawn, and in no language: how the numbers are said is the
 * component's.
 *
 * A change of the document makes anew only the blocks it touched, so what
 * was counted of a block is kept by the block: a letter typed into a long
 * page counts one paragraph again and not the page.
 */
import type { Node as DocumentNode } from '@tiptap/pm/model';

export interface DocHeading {
  /** Where the heading is in the document. */
  readonly pos: number;
  readonly level: 1 | 2 | 3;
  readonly text: string;
}

export interface DocStats {
  /** Letters, spaces with them; an emoji of one code point is one. */
  readonly characters: number;
  readonly charactersWithoutSpaces: number;
  readonly words: number;
  /** How long it takes to read, in whole minutes; 0 for a body without words. */
  readonly minutes: number;
  /** The same tasks as on the badge of a card (body-text.ts). */
  readonly tasks: { readonly done: number; readonly total: number };
  readonly headings: readonly DocHeading[];
}

interface Counts {
  characters: number;
  spaces: number;
  words: number;
  /** Letters read one by one: Hangul syllables, kana and ideographs. */
  letters: number;
  /** Words spelled out, those with such a letter after them too (`Svelte5` of `Svelte5를`). */
  spelled: number;
}

/** Letters read one by one, a minute. */
const LETTERS_A_MINUTE = 500;
/** Spelled words, a minute. */
const SPELLED_A_MINUTE = 220;

/** Ideographs and kana: no space tells where a word of them ends, so each counts as one. */
const UNSPACED = String.raw`\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}`;
const SPACED = String.raw`(?:(?![${UNSPACED}])[\p{L}\p{N}\p{M}])+`;
/** A word: one of those, or letters and digits together with what joins them (`don't`, `3.14`). */
const WORD = new RegExp(`[${UNSPACED}]|${SPACED}(?:['’.,_-]${SPACED})*`, 'gu');
/** One with Hangul in it goes on to the next space, whatever signs are in it (`C++를`, `배포(CI)는`). */
const KOREAN = new RegExp(String.raw`[${UNSPACED}]|[\p{L}\p{N}][^${UNSPACED}]*`, 'gu');
const HANGUL = /\p{Script=Hangul}/u;
const READ = String.raw`${UNSPACED}\p{Script=Hangul}`;
const LETTER = new RegExp(`[${READ}]`, 'gu');
const SPELLED = new RegExp(
  String.raw`(?![${READ}])[\p{L}\p{N}](?:['’.,_-]?(?![${READ}])[\p{L}\p{N}\p{M}])*`,
  'gu',
);
const SPACE = /\s/g;
/** A letter written as two code units. */
const PAIR = /[\uD800-\uDBFF][\uDC00-\uDFFF]/g;

const times = (text: string, pattern: RegExp): number => text.match(pattern)?.length ?? 0;

const counted = new WeakMap<DocumentNode, Counts>();

/** What the text of a line counts; a mention, a reference and a formula are no text of it, but part words. */
function countsOf(block: DocumentNode): Counts {
  let counts = counted.get(block);
  if (!counts) {
    const parted = block.textBetween(0, block.content.size, undefined, '\n').normalize('NFC');
    const text = parted.replaceAll('\n', '');
    const words = parted
      .split(SPACE)
      .reduce((sum, part) => sum + times(part, HANGUL.test(part) ? KOREAN : WORD), 0);
    counts = {
      characters: text.length - times(text, PAIR),
      spaces: times(text, SPACE),
      words,
      letters: times(text, LETTER),
      spelled: times(parted, SPELLED),
    };
    counted.set(block, counts);
  }
  return counts;
}

/**
 * The numbers of a body and its headings of level 1 to 3, those without words left out.
 * `leafText` names what stands in a heading and is no text (a person, a page).
 */
export function docStats(
  doc: DocumentNode,
  leafText: (leaf: DocumentNode) => string = () => '',
): DocStats {
  const sum: Counts = { characters: 0, spaces: 0, words: 0, letters: 0, spelled: 0 };
  const tasks = { done: 0, total: 0 };
  const headings: DocHeading[] = [];
  doc.descendants((node, pos) => {
    if (node.type.name === 'taskItem') {
      tasks.total += 1;
      if (node.attrs.checked === true) tasks.done += 1;
    }
    if (!node.isTextblock) return true;
    const counts = countsOf(node);
    sum.characters += counts.characters;
    sum.spaces += counts.spaces;
    sum.words += counts.words;
    sum.letters += counts.letters;
    sum.spelled += counts.spelled;
    if (node.type.name === 'heading') {
      const level = node.attrs.level as number;
      const text = node
        .textBetween(0, node.content.size, undefined, leafText)
        .replace(/\s+/g, ' ')
        .trim();
      if (text !== '' && (level === 1 || level === 2 || level === 3)) {
        headings.push({ pos, level, text });
      }
    }
    return false;
  });
  return {
    characters: sum.characters,
    charactersWithoutSpaces: sum.characters - sum.spaces,
    words: sum.words,
    minutes: Math.ceil(sum.letters / LETTERS_A_MINUTE + sum.spelled / SPELLED_A_MINUTE),
    tasks,
    headings,
  };
}
