/**
 * The chapters and lectures of an online course, read from what its lecture page was copied
 * as (plain lines, or the rows of a table with tabs between the cells), or counted out as a
 * numbered series: what a course's outline is made from in one go.
 *
 * Each line is read on its own, in its order: a heading of a chapter, a lecture with how long
 * it is at its end, or how long the lecture above it is. What is not understood stays in the
 * title, so that nothing pasted is lost without the reader seeing it. A line is read word by
 * word from its end and by patterns bound to its start, never by a search through all of it.
 */
import { UNIT_AMOUNT_MAX, UNIT_AMOUNT_MIN, type AmountUnit } from './course-schedule.ts';

export interface StudyAmount {
  readonly amount: number;
  readonly amountUnit: AmountUnit;
}

/** A chapter, or a lecture of the chapter before it, in the order of the outline. */
export interface SyllabusEntry {
  readonly kind: 'chapter' | 'unit';
  readonly title: string;
  readonly amount: number | null;
  readonly amountUnit: AmountUnit | null;
}

/** An entry as it is listed before it is made: `key` stays with it whatever is taken out. */
export interface SyllabusItem extends SyllabusEntry {
  readonly key: number;
}

/** The most lectures made at once, and the most chapters they are in. */
export const LECTURE_BATCH_MAX = 150;
export const CHAPTER_BATCH_MAX = 50;
/**
 * The most lines of a paste that are read, empty ones not counted. A list as long as can be
 * made at once is some hundreds, however many cells a page copies to lines of their own; past
 * these a paste is of something else, or of lines that never make a lecture (`58분`).
 */
export const LECTURE_SYLLABUS_MAX_LINES = 4_000;
/** The most characters of a line that are read: a lecture's name is far shorter. */
const LINE_MAX = 500;
/** The most characters of a paste that are looked at, its empty lines and long ones as well. */
const PASTE_MAX = LECTURE_SYLLABUS_MAX_LINES * LINE_MAX;
/** An amount is at most this many words: `1 시간 15 분 30 초`. */
const AMOUNT_WORDS = 6;

const OPENERS: Readonly<Record<string, string>> = { ')': '(', ']': '[', '>': '<', '】': '【' };
/** Cells of a table that name its columns. */
const COLUMN_NAMES = new Set(
  '번호 no no. # 회차 차시 강 강의 강의명 강좌명 강의제목 제목 목차 시간 강의시간 재생시간 분량 title lecture duration time length'.split(
    ' ',
  ),
);
const isColumnName = (cell: string): boolean =>
  COLUMN_NAMES.has(cell.toLowerCase().replaceAll(' ', ''));
/** What only a button beside a lecture says, wherever it stands. */
const PRESSED = '수강하기 학습하기 재생하기 바로보기 이어보기 다시보기 강의보기'.split(' ');
/** Cells and lines that are buttons beside a lecture, and say nothing of it. */
const BUTTONS = new Set([
  ...PRESSED,
  ...'수강 맛보기 미리보기 재생 자료 강의자료 다운로드 교안 play watch preview download'.split(' '),
]);

const NUMBER = String.raw`(\d{1,3}(?:,\d{3})+|\d{1,6})`;
const CLOCK = /^(?:(\d{1,3}):)?(\d{1,3}):([0-5]\d)$/;
const DURATION =
  /^(?:(\d{1,3}(?:\.\d)?) ?(?:시간|hours?|hrs?|h))? ?(?:(\d{1,3}(?:,\d{3})+|\d{1,6}) ?(?:분|minutes?|mins?|m))? ?(?:(\d{1,2}) ?(?:초|seconds?|secs?|s))?$/i;
const PAGES = new RegExp(`^${NUMBER} ?(?:쪽|페이지|pages?|pp?)$`, 'i');
const PROBLEMS = new RegExp(`^${NUMBER} ?(?:문항|문제|제|problems?|questions?|q)$`, 'i');
const AMOUNT_NAME = /^(?:총|약|강의 ?시간|재생 ?시간|시간|분량|duration|time)[ :]+/i;

const HEADINGS: readonly RegExp[] = [
  // As Markdown has it, a space after the marks: `#1 Introduction` is the first of a playlist.
  /^#{1,6} (?=\S)/,
  // [1단원], [제2장], [PART 1]
  /^\[(?:제 ?)?\d{1,3} ?(?:단원|장|부|편|파트)\]/,
  /^\[(?:part|chapter|unit|section) ?[\dIVX]{1,4}\]/i,
  // Ⅰ. and II. (but not a word that begins with an I)
  /^[Ⅰ-Ⅻ](?:[ .)]|$)/,
  /^(?=[IVX])X{0,2}(?:IX|IV|V?I{0,3})[.)](?: |$)/,
  // 1장, 제2단원, 3주차
  /^(?:제 ?)?\d{1,3} ?(?:단원|장|부|편|주차)(?:[ .:)\-–]|$)/,
  // Part 1, Chapter 2, 파트 3
  /^(?:part|chapter|unit|section|module|week|ch\.?|파트|챕터|섹션) ?(?:\d{1,3}|[IVX]{1,4}|[Ⅰ-Ⅻ])(?:[ .:)\-–]|$)/i,
];
/** The number of a lecture: `01강`, `제3강`, `2회차`, `Lecture 4`; what it is counted in, or by. */
const LECTURE_NUMBER =
  /^(?:제 ?)?(?:\d{1,4} ?(강|회차|회|차시|교시)|(lecture|lec\.?|ep\.?) ?\d{1,4})(?=[ .:)\-–]|$)/i;
/** The number of a lecture after the name of its chapter, where a `3회` may be a part of the name. */
const LECTURE_NUMBER_WITHIN =
  /[ \]](?:제 ?)?(?:\d{1,4} ?(?:강|회차|차시)|lecture \d{1,4})(?:[ .:]|$)/i;
/** A number and nothing else: `1`, `01.`, `#3`. */
const BARE_NUMBER = /^#?\d{1,4}\.?$/;
/** A title after such a number: `2. 연속`, `#2 Setup`; not `2026 수능 대비`. */
const NUMBERED = /^(?:#\d{1,4}|\d{1,4}\.) /;
/** When a lecture came out, how much of it was played, and a length of nothing. */
const DATE_RATE_OR_NONE =
  /^(?:\d{2,4}[.\-/]\d{1,2}[.\-/]\d{1,2}\.?|\d{1,3} ?%|(?:0{1,2}:){1,2}00|0 ?분)$/;
const BULLET = /^(?:[-*•·▶▷■□◦✓✔] |\[[ xX]?\] )/;

const wholeNumber = (text: string | undefined): number => Number((text ?? '0').replaceAll(',', ''));

const amountOf = (value: number, amountUnit: AmountUnit): StudyAmount => ({
  amount: Math.min(UNIT_AMOUNT_MAX, Math.max(UNIT_AMOUNT_MIN, Math.ceil(value))),
  amountUnit,
});

/**
 * `text` with one space where it had any, and every full-width letter, digit and bracket as
 * the plain one: the same length as what is kept of the line, so that a place found in one
 * is the place in the other.
 */
const plainOf = (line: string): string =>
  line.replace(/[\uFF01-\uFF5E]/g, (wide) => String.fromCharCode(wide.charCodeAt(0) - 0xfee0));

/** How much study `text` says as a whole; seconds count for a minute begun. None for 0. */
export function readStudyAmount(text: string): StudyAmount | undefined {
  const said = plainOf(text.trim()).replace(AMOUNT_NAME, '');
  const clock = CLOCK.exec(said);
  const span = clock ?? DURATION.exec(said);
  if (span) {
    const minutes = Number(span[1] ?? 0) * 60 + wholeNumber(span[2]) + Number(span[3] ?? 0) / 60;
    // Not yet up, a lecture is listed as 0 minutes long: that is no amount.
    return minutes > 0 ? amountOf(minutes, 'minutes') : undefined;
  }
  const pages = wholeNumber(PAGES.exec(said)?.[1]);
  if (pages > 0) return amountOf(pages, 'pages');
  const problems = wholeNumber(PROBLEMS.exec(said)?.[1]);
  return problems > 0 ? amountOf(problems, 'problems') : undefined;
}

/** What a bracket holds, where all of it is amounts (`58분, 20문항`): the minutes, or the first. */
function bracketAmount(inside: string): StudyAmount | undefined {
  const parts = inside.split(/[,/|·]/).map(readStudyAmount);
  if (parts.includes(undefined)) return readStudyAmount(inside);
  return parts.find((part) => part?.amountUnit === 'minutes') ?? parts[0];
}

interface Read {
  readonly title: string;
  readonly found?: StudyAmount | undefined;
}

/** `line` without the amount at its end, and the amount; the line as it is where there is none. */
function splitAmount(line: string): Read {
  const plain = plainOf(line);
  const opener = OPENERS[plain.at(-1) ?? ''];
  if (opener !== undefined) {
    const from = plain.lastIndexOf(opener);
    const found = from < 0 ? undefined : bracketAmount(plain.slice(from + 1, -1));
    return found ? { title: withoutTail(line.slice(0, from)), found } : { title: line };
  }
  const words = plain.split(' ');
  for (let count = Math.min(AMOUNT_WORDS, words.length); count > 0; count -= 1) {
    const tail = words.slice(-count).join(' ');
    const found = readStudyAmount(tail);
    if (found) return { title: withoutTail(line.slice(0, line.length - tail.length)), found };
  }
  return { title: line };
}

/** The amount `text` is, and nothing else: `58분`, `(58분)`. */
function wholeAmount(text: string): StudyAmount | undefined {
  const { title, found } = splitAmount(text);
  return title === '' ? found : undefined;
}

/** Whether `text` is a button, in brackets or not: `수강하기`, `[맛보기]`. */
const isButton = (text: string): boolean =>
  BUTTONS.has(text.toLowerCase().replace(/^[[(<]|[\])>]$/g, ''));

/**
 * A line as a lecture. The buttons at its end go with the amount before them; without one, a
 * word that may be of the title (`기출 자료`) stays, and only what nothing but a button says goes.
 */
function readLine(line: string): Read {
  const words = line.split(' ');
  while (words.length > 1 && isButton(words.at(-1) ?? '')) words.pop();
  const read = splitAmount(words.join(' '));
  if (read.found) return read;
  const kept = line.split(' ');
  while (kept.length > 1 && PRESSED.includes(kept.at(-1) ?? '')) kept.pop();
  return splitAmount(kept.join(' '));
}

/** `text` without the spaces and the marks at its end that parted it from what followed. */
function withoutTail(text: string): string {
  let end = text.length;
  while (end > 0 && ' -–—|/·,:~'.includes(text.charAt(end - 1))) end -= 1;
  return text.slice(0, end);
}

const chapter = (title: string): SyllabusEntry => ({
  kind: 'chapter',
  title,
  amount: null,
  amountUnit: null,
});

/** The title of the chapter `line` is the heading of; undefined for a lecture's line. */
function chapterTitle(line: string): string | undefined {
  const plain = plainOf(line);
  const heading = HEADINGS.map((pattern) => pattern.exec(plain)?.[0]).find((one) => one);
  if (!heading) return undefined;
  // A line that names the chapter before its lecture (`[1단원] 제3강 …`) is the lecture's.
  const rest = plain.slice(heading.length);
  if (LECTURE_NUMBER.test(rest.trimStart()) || LECTURE_NUMBER_WITHIN.test(rest)) return undefined;
  return heading.startsWith('#') ? line.slice(heading.length).trim() : line;
}

/**
 * A row of a table as a lecture: the amount is of the cell that is one, minutes before pages or
 * problems, wherever it stands; what the cells left say is the title. A chapter's is not taken
 * out of its name.
 */
function readRow(cells: readonly string[]): Read {
  const [first = '', ...rest] = cells;
  const amounts = rest.map(wholeAmount);
  const whole = amounts.find((one) => one?.amountUnit === 'minutes') ?? amounts.find((one) => one);
  const read = readLine([beforeTitle(first), ...rest.filter((_, at) => !amounts[at])].join(' '));
  return whole && (whole.amountUnit === 'minutes' || read.found?.amountUnit !== 'minutes')
    ? { title: read.title, found: whole }
    : read;
}

/** What the lectures of a list are counted in: `강`, `회`, or `#` for a bare number. */
function counterOf(line: string): string | undefined {
  const plain = plainOf(line);
  const number = LECTURE_NUMBER.exec(plain);
  if (number) return (number[1] ?? number[2])?.toLowerCase();
  return BARE_NUMBER.test(plain) || NUMBERED.test(plain) ? '#' : undefined;
}

const isOnlyNumber = (line: string): boolean => {
  const plain = plainOf(line);
  return BARE_NUMBER.test(plain) || LECTURE_NUMBER.exec(plain)?.[0].length === plain.length;
};

/**
 * Whether `line`, or the row it is of, begins the next entry rather than being the title the
 * number `waiting` waits for: another number, one counted as it is, or a chapter.
 */
const beginsNext = (waiting: string, line: string, first: string): boolean =>
  isOnlyNumber(first) || counterOf(line) === counterOf(waiting) || chapterTitle(line) !== undefined;

/** `number` before a title: `1` as `1.`, any other as it is. */
const beforeTitle = (number: string): string => (/^\d+$/.test(number) ? `${number}.` : number);

/** The cells of a line that say something of its lecture; none for a line of column names. */
function cellsOf(raw: string): string[] {
  const cells = raw
    .split('\t')
    .map((cell) => cell.replace(/\s+/g, ' ').trim())
    .filter((cell) => cell !== '' && !isButton(cell) && !DATE_RATE_OR_NONE.test(plainOf(cell)));
  const named = cells.length > 1 && cells.every(isColumnName);
  return named ? [] : cells;
}

interface Entry {
  readonly kind: SyllabusEntry['kind'];
  readonly title: string;
  found?: StudyAmount | undefined;
}

/**
 * The lines of `text` that are read: those that are not empty, each to its bound and no more
 * of them than theirs; and whether something after them was left. Told in one walk over no
 * more of the text than its own bound, before any pattern is tried on a line.
 */
function linesOf(text: string): { readonly lines: readonly string[]; readonly isCut: boolean } {
  const lines: string[] = [];
  const end = Math.min(text.length, PASTE_MAX);
  let from = 0;
  for (let at = 0; at <= end; at += 1) {
    if (at < end && text[at] !== '\n' && text[at] !== '\r') continue;
    if (at > from) {
      if (lines.length === LECTURE_SYLLABUS_MAX_LINES) return { lines, isCut: true };
      lines.push(text.slice(from, Math.min(at, from + LINE_MAX)));
    }
    from = at + 1;
  }
  return { lines, isCut: end < text.length };
}

/** The entries of `lines`, no further than one more than can be made at once. */
function entriesOf(lines: readonly string[]): Entry[] {
  const entries: Entry[] = [];
  const count = { chapter: 0, unit: 0 };
  const add = (entry: Entry): void => {
    entries.push(entry);
    count[entry.kind] += 1;
  };
  let waiting = '';
  for (const raw of lines) {
    if (count.unit > LECTURE_BATCH_MAX || count.chapter > CHAPTER_BATCH_MAX) return entries;
    const cells = cellsOf(raw);
    if (cells.length === 0) continue;
    const line = cells.join(' ').replace(BULLET, '');
    const alone = cells.length === 1 ? wholeAmount(line) : undefined;
    if (alone) {
      const above = entries.at(-1);
      if (waiting !== '') add({ kind: 'unit', title: waiting, found: alone });
      else if (above?.kind === 'unit' && isNearer(alone, above.found)) above.found = alone;
      waiting = '';
      continue;
    }
    if (waiting !== '' && beginsNext(waiting, line, cells.length > 1 ? (cells[0] ?? '') : line)) {
      add({ kind: 'unit', title: waiting });
      waiting = '';
    }
    const heading = waiting === '' ? chapterTitle(line) : undefined;
    if (heading !== undefined) add({ kind: 'chapter', title: heading });
    else if (waiting === '' && cells.length === 1 && isOnlyNumber(line)) waiting = line;
    else {
      const { title, found } = cells.length > 1 ? readRow(cells) : readLine(line);
      add({ kind: 'unit', title: `${beforeTitle(waiting)} ${title}`.trim(), found });
      waiting = '';
    }
  }
  if (waiting !== '') add({ kind: 'unit', title: waiting });
  return entries;
}

/** Whether an amount on a line of its own is the lecture's above: its first, or minutes over pages. */
const isNearer = (alone: StudyAmount, found: StudyAmount | undefined): boolean =>
  !found || (alone.amountUnit === 'minutes' && found.amountUnit !== 'minutes');

/** What is read of a syllabus. */
export interface SyllabusReading {
  readonly entries: readonly SyllabusEntry[];
  /** Lines were left unread: what is listed is not all that was pasted. */
  readonly isCut: boolean;
}

/**
 * The chapters and lectures `text` lists. A lecture without an amount of its own is given
 * `defaultMinutes`, or none (`null`). A page whose cells were copied to lines of their own
 * reads as one: a number alone waits for its title, an amount alone is of the line above.
 * Of a list too long to be made at once, only so much is read that this shows, and of any
 * text no more than its first lines.
 */
export function parseLectureSyllabus(text: string, defaultMinutes: number | null): SyllabusReading {
  const { lines, isCut } = linesOf(text);
  const entries = entriesOf(lines).map(({ kind, title, found }) => {
    if (kind === 'chapter') return chapter(title);
    const given = found ?? (defaultMinutes === null ? null : amountOf(defaultMinutes, 'minutes'));
    return {
      kind,
      title,
      amount: given?.amount ?? null,
      amountUnit: given?.amountUnit ?? null,
    };
  });
  return { entries, isCut };
}

/** Whether `totals` is more than can be made at once. */
export const isTooMany = ({ chapters, lectures }: SyllabusTotals): boolean =>
  lectures > LECTURE_BATCH_MAX || chapters > CHAPTER_BATCH_MAX;

export interface LectureSeries {
  readonly from: number;
  readonly to: number;
  /** What each lecture is called before its number, or around it where it has a `#`. */
  readonly name: string;
  readonly amount: number | null;
  readonly amountUnit: AmountUnit;
  /** The number of a lecture as the reader's language says it: `1강`. */
  readonly numbered: (number: string) => string;
}

export type SeriesIssue = 'range' | 'too_many';

/** Why no series runs from `from` to `to`; undefined where one does. */
export function seriesIssue(from: number, to: number): SeriesIssue | undefined {
  const isNumber = (value: number): boolean =>
    Number.isInteger(value) && value >= 0 && value <= 9_999;
  if (!isNumber(from) || !isNumber(to) || to < from) return 'range';
  return to - from + 1 > LECTURE_BATCH_MAX ? 'too_many' : undefined;
}

/** The lectures of a series, none where there is an issue with it (`seriesIssue`). */
export function lectureSeries(series: LectureSeries): SyllabusEntry[] {
  const { from, to, amount, amountUnit, numbered } = series;
  if (seriesIssue(from, to) !== undefined) return [];
  const name = series.name.trim();
  // Under a name the numbers are one width, so that a list by name is in their order.
  const width = name === '' ? 1 : Math.max(2, String(to).length);
  return Array.from({ length: to - from + 1 }, (_, at) => {
    const number = String(from + at).padStart(width, '0');
    const title = name.includes('#')
      ? name.replaceAll('#', number)
      : [name, numbered(number)].filter((part) => part !== '').join(' ');
    return { kind: 'unit', title, amount, amountUnit: amount === null ? null : amountUnit };
  });
}

export interface SyllabusTotals {
  readonly chapters: number;
  readonly lectures: number;
  readonly minutes: number;
}

export function syllabusTotals(entries: readonly SyllabusEntry[]): SyllabusTotals {
  const lectures = entries.filter((entry) => entry.kind === 'unit');
  return {
    chapters: entries.length - lectures.length,
    lectures: lectures.length,
    minutes: lectures.reduce(
      (sum, { amount, amountUnit }) => sum + (amountUnit === 'minutes' ? (amount ?? 0) : 0),
      0,
    ),
  };
}
