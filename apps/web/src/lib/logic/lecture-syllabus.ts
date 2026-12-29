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

/** The most lectures made at once. */
export const LECTURE_BATCH_MAX = 150;
/** The most characters of a line that are read: a lecture's name is far shorter. */
const LINE_MAX = 500;
/** An amount is at most this many words: `1 시간 15 분`. */
const AMOUNT_WORDS = 4;

const OPENERS: Readonly<Record<string, string>> = { ')': '(', ']': '[', '>': '<', '】': '【' };
/** Cells of a table that name its columns. */
const COLUMN_NAMES = new Set(
  '번호 no no. # 회차 차시 강 강의 강의명 강좌명 강의제목 제목 목차 시간 강의시간 재생시간 분량 title lecture duration time length'.split(
    ' ',
  ),
);
/** Cells of a table that are buttons beside a lecture, and say nothing of it. */
const BUTTONS = new Set(
  '수강하기 수강 학습하기 맛보기 미리보기 재생 자료 강의자료 다운로드 교안 play preview download'.split(
    ' ',
  ),
);

const NUMBER = String.raw`(\d{1,3}(?:,\d{3})+|\d{1,6})`;
const CLOCK = /^(?:(\d{1,3}):)?(\d{1,3}):([0-5]\d)$/;
const DURATION =
  /^(?:(\d{1,3}(?:\.\d)?) ?(?:시간|hours?|hrs?|h))? ?(?:(\d{1,3}(?:,\d{3})+|\d{1,6}) ?(?:분|minutes?|mins?|m))? ?(?:(\d{1,2}) ?(?:초|seconds?|secs?|s))?$/i;
const PAGES = new RegExp(`^${NUMBER} ?(?:쪽|페이지|pages?|pp?)$`, 'i');
const PROBLEMS = new RegExp(`^${NUMBER} ?(?:문항|문제|제|problems?|questions?|q)$`, 'i');
const AMOUNT_NAME = /^(?:총|약|강의 ?시간|재생 ?시간|시간|분량|duration|time)[ :]+/i;

const HEADINGS: readonly RegExp[] = [
  /^#{1,6} ?(?=\S)/,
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
/** The number of a lecture: `01강`, `제3강`, `2회차`, `Lecture 4`. */
const LECTURE_NUMBER =
  /^(?:제 ?)?(?:\d{1,4} ?(?:강|회차|회|차시|교시)|(?:lecture|lec\.?|ep\.?) ?\d{1,4})(?=[ .:)\-–]|$)/i;
const LECTURE_NUMBER_WITHIN =
  /(?:^|[ \]])(?:\d{1,4} ?(?:강|회차|차시)|lecture \d{1,4})(?:[ .:]|$)/i;
const BARE_NUMBER = /^\d{1,4}\.?$/;
const DATE_OR_RATE = /^(?:\d{2,4}[.\-/]\d{1,2}[.\-/]\d{1,2}\.?|\d{1,3} ?%)$/;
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

/** `line` without the amount at its end, and the amount; the line as it is where there is none. */
function splitAmount(line: string): { title: string; found?: StudyAmount | undefined } {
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
  // A line that names the chapter before its lecture (`[1단원] 01강 …`) is the lecture's.
  if (!heading || LECTURE_NUMBER_WITHIN.test(plain.slice(heading.length))) return undefined;
  return heading.startsWith('#') ? line.slice(heading.length).trim() : line;
}

/** The cells of a table's row that say something of its lecture, as one line. */
function rowLine(cells: readonly string[]): string {
  const [first = '', ...rest] = cells;
  const said = rest.filter(
    (cell) => !BUTTONS.has(cell.toLowerCase()) && !DATE_OR_RATE.test(plainOf(cell)),
  );
  const number = BARE_NUMBER.test(first) && !first.endsWith('.') ? `${first}.` : first;
  return [number, ...said].join(' ');
}

const isColumnNames = (cells: readonly string[]): boolean =>
  cells.length > 1 && cells.every((cell) => COLUMN_NAMES.has(cell.toLowerCase()));

const isOnlyNumber = (line: string): boolean =>
  LECTURE_NUMBER.exec(plainOf(line))?.[0].length === line.length;

/**
 * The chapters and lectures `text` lists. A lecture without an amount of its own is given
 * `defaultMinutes`, or none (`null`). A page whose cells were copied to lines of their own
 * reads as one: a number alone waits for its title, an amount alone is of the line above.
 */
export function parseLectureSyllabus(text: string, defaultMinutes: number | null): SyllabusEntry[] {
  const entries: { kind: SyllabusEntry['kind']; title: string; found?: StudyAmount | undefined }[] =
    [];
  let waiting = '';
  for (const raw of text.split(/\r\n|\r|\n/)) {
    const cells = raw
      .slice(0, LINE_MAX)
      .split('\t')
      .map((cell) => cell.replace(/\s+/g, ' ').trim())
      .filter((cell) => cell !== '');
    if (cells.length === 0 || isColumnNames(cells)) continue;
    const line = (cells.length > 1 ? rowLine(cells) : (cells[0] ?? '')).replace(BULLET, '');
    const alone = readStudyAmount(line);
    const above = entries.at(-1);
    if (alone && waiting === '') {
      if (above?.kind === 'unit' && !above.found) above.found = alone;
      continue;
    }
    const heading = waiting === '' ? chapterTitle(line) : undefined;
    if (heading !== undefined) {
      entries.push({ kind: 'chapter', title: heading });
    } else if (waiting === '' && isOnlyNumber(line)) {
      waiting = line;
    } else {
      const { title, found } = splitAmount(waiting === '' ? line : `${waiting} ${line}`);
      entries.push({ kind: 'unit', title, found });
      waiting = '';
    }
  }
  if (waiting !== '') entries.push({ kind: 'unit', title: waiting });
  return entries.map(({ kind, title, found }) => {
    if (kind === 'chapter') return chapter(title);
    const given = found ?? (defaultMinutes === null ? null : amountOf(defaultMinutes, 'minutes'));
    return {
      kind,
      title,
      amount: given?.amount ?? null,
      amountUnit: given?.amountUnit ?? null,
    };
  });
}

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
