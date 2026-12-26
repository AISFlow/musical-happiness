/**
 * The commands of the palette (⌘K), found by what is typed. `>` at the head of
 * the field asks for commands alone; without it a few are offered under what
 * the search found, and only for words a command starts with.
 *
 * A command has a name in every language and the other words for it, and each
 * is compared by the keys that type it: Hangul by its letters, so that a
 * syllable still being composed finds it (`칻` on the way to `카드`), by the
 * first consonants alone (`ㅅㅋㄷ`), and by the keys of the other layout, for
 * words typed with the input method left on or off (`ekzm` is `다크`).
 */

/** Hangul taken apart, given by who asks: `editor/letters.ts` is a layer above this one. */
export interface Spelling {
  /** A text as the letters that type it, without spaces, in small letters. */
  readonly letters: (text: string) => string;
  /** The first consonant of each syllable, other characters as they are. */
  readonly initials: (text: string) => string;
}

/** What is found by its names: the one shown, the same in other languages, other words for it. */
export interface Named {
  readonly names: readonly string[];
}

/** How many commands are offered under what the search found. */
export const COMMANDS_OFFERED = 3;
/** The fewest letters that offer a command there: fewer start too many words. */
const OFFERED_FROM = 3;

/** The mark of the commands, as a keyboard and as a full-width input method give it. */
const MARK = /^\s*[>＞]/;

/** What is typed after `>`; undefined where the field asks for no commands. */
export function commandText(typed: string): string | undefined {
  const mark = MARK.exec(typed);
  return mark ? typed.slice(mark[0].length).trim() : undefined;
}

/** The field as it asks for commands (`on`) or for the search, with the same words. */
export function withCommands(typed: string, on: boolean): string {
  const words = commandText(typed) ?? typed;
  return on ? `>${words}` : words;
}

/** Each letter of Hangul and the key it is on, on the layout of two sets (두벌식). */
const LAYOUT =
  'ㅂqㅈwㄷeㄱrㅅtㅛyㅕuㅑiㅐoㅔpㅁaㄴsㅇdㄹfㅎgㅗhㅓjㅏkㅣlㅋzㅌxㅊcㅍvㅠbㅜnㅡmㅃqㅉwㄸeㄲrㅆtㅒoㅖp';
const KEY_OF = new Map((LAYOUT.match(/../g) ?? []).map((pair) => [pair.charAt(0), pair.charAt(1)]));

function keystrokes(letters: string): string {
  return Array.from(letters, (letter) => KEY_OF.get(letter) ?? letter).join('');
}

const wordsOf = (text: string): string[] => text.split(/[\s:·/-]+/).filter(Boolean);
const CONSONANTS = /^[ㄱ-ㅎ]+$/;

/** Whether the letters of `wanted` stand in `letters` in their order, others between them. */
function inOrder(letters: string, wanted: string): boolean {
  let at = 0;
  for (const letter of letters) if (letter === wanted[at]) at += 1;
  return at === wanted.length;
}

/** How far a name is from what is typed, 0 the nearest; undefined where it is not found by it. */
function distance(name: string, typed: string, spelling: Spelling): number | undefined {
  const wanted = spelling.letters(typed);
  const parts = wordsOf(typed).map((part) => spelling.letters(part));
  // Only what stands between words (`/`): every name would have all of none.
  if (wanted === '' || parts.length === 0) return undefined;
  const letters = spelling.letters(name);
  if (letters === wanted) return 0;
  if (letters.startsWith(wanted)) return 1;
  // The name read from each of its words on: `card` in `New card`.
  const words = wordsOf(name);
  const tails = words.map((_, at) => spelling.letters(words.slice(at).join('')));
  if (tails.some((tail) => tail.startsWith(wanted))) return 2;
  if (parts.every((part) => tails.some((tail) => tail.startsWith(part)))) return 3;
  if (CONSONANTS.test(wanted) && spelling.initials(name).includes(wanted)) return 3;
  if (letters.includes(wanted)) return 4;
  const keys = keystrokes(wanted);
  if (tails.some((tail) => keystrokes(tail).startsWith(keys))) return 5;
  const starts = tails.some((tail) => tail.startsWith(wanted.charAt(0)) && inOrder(tail, wanted));
  return wanted.length > 1 && starts ? 6 : undefined;
}

/** The commands `typed` finds, the nearest first and otherwise in their order; all for nothing typed. */
export function rankCommands<T extends Named>(
  commands: readonly T[],
  typed: string,
  spelling: Spelling,
): T[] {
  if (typed.trim() === '') return [...commands];
  return commands
    .flatMap((command) => {
      const far = command.names
        .map((name) => distance(name, typed, spelling))
        .filter((each) => each !== undefined);
      return far.length > 0 ? [{ command, far: Math.min(...far) }] : [];
    })
    .sort((a, b) => a.far - b.far)
    .map(({ command }) => command);
}

/**
 * The commands offered under what the search found: those with a name that
 * starts with the whole of what is typed. Nothing nearer to a guess: these
 * are words to find something by, and a command among the hits is in the way.
 */
export function offeredCommands<T extends Named>(
  commands: readonly T[],
  typed: string,
  spelling: Spelling,
): T[] {
  const wanted = spelling.letters(typed);
  if (wanted.length < OFFERED_FROM) return [];
  return commands
    .filter((command) => command.names.some((name) => spelling.letters(name).startsWith(wanted)))
    .slice(0, COMMANDS_OFFERED);
}
