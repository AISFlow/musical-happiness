/**
 * The cells of a spreadsheet read as property values, and what a column is
 * inferred as, for the in-memory backend: the server's rules
 * (`crates/model/src/spreadsheet_import/{cells,infer}.rs`), held to the same
 * cases (`contracts/spreadsheet-vectors.json`).
 */
import type { PropertyType } from '../../logic/wire.ts';

const CHECKED = ['true', 'yes', 'y', '1', 'o', '예', '완료', '✓', '✔', 'checked'];
const UNCHECKED = ['false', 'no', 'n', '0', 'x', '아니오', '아니요', '미완료', 'unchecked'];
const TITLE_HEADERS = [
  '제목',
  '이름',
  '할 일',
  '할일',
  '카드',
  'title',
  'name',
  'task',
  'summary',
  'subject',
];
const SELECT_HEADERS = [
  '상태',
  '우선순위',
  '분류',
  '카테고리',
  '단계',
  '구분',
  'status',
  'priority',
  'stage',
  'type',
  'category',
  'state',
  'phase',
];
/** The most labels a column inferred as a select has, and the longest of them. */
export const SELECT_MAX_LABELS = 24;
export const SELECT_MAX_LABEL_CHARS = 60;

const DIGITS = /^[0-9]*$/;

export function parseCheckbox(text: string): boolean | undefined {
  const word = text.trim().toLowerCase();
  if (CHECKED.includes(word)) return true;
  if (UNCHECKED.includes(word)) return false;
  return undefined;
}

function plainWhole(whole: string): string | undefined {
  if (!whole.includes(',')) return DIGITS.test(whole) ? whole : undefined;
  const [first = '', ...groups] = whole.split(',');
  if (first === '' || first.length > 3 || !DIGITS.test(first)) return undefined;
  if (groups.some((group) => group.length !== 3 || !DIGITS.test(group))) return undefined;
  return first + groups.join('');
}

/** A number as written, without its grouping commas: `1,200` is `1200`; undefined when it is none. */
export function parseNumber(text: string): string | undefined {
  const trimmed = text.trim();
  const negative = trimmed.startsWith('-');
  const unsigned = negative ? trimmed.slice(1) : trimmed.replace(/^\+/, '');
  const at = unsigned.search(/[eE]/);
  const mantissa = at === -1 ? unsigned : unsigned.slice(0, at);
  const exponent = at === -1 ? undefined : unsigned.slice(at + 1);
  const dot = mantissa.indexOf('.');
  const fraction = dot === -1 ? undefined : mantissa.slice(dot + 1);
  const whole = plainWhole(dot === -1 ? mantissa : mantissa.slice(0, dot));
  if (whole === undefined) return undefined;
  if (fraction !== undefined && (fraction === '' || !DIGITS.test(fraction))) return undefined;
  if (whole === '' && fraction === undefined) return undefined;
  if (exponent !== undefined) {
    const digits = exponent.replace(/^[+-]/, '');
    if (digits === '' || !DIGITS.test(digits)) return undefined;
  }
  const value = `${negative ? '-' : ''}${whole === '' ? '0' : whole}${
    fraction === undefined ? '' : `.${fraction}`
  }${exponent === undefined ? '' : `e${exponent}`}`;
  return Number.isFinite(Number(value)) ? value : undefined;
}

function isCalendarDate(year: number, month: number, day: number): boolean {
  if (year < 1 || year > 9999 || month < 1 || month > 12 || day < 1) return false;
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1] ?? 0;
  return day <= days;
}

function trailingIsTimeOrEnd(rest: string): boolean {
  if (rest.trim() === '') return true;
  if (!/^\s/.test(rest)) return false;
  const time = rest.trim();
  const hours = time.split(/[: .]/)[0] ?? '';
  return (
    hours !== '' &&
    hours.length <= 2 &&
    Array.from(time).every((c) => /[0-9]/.test(c) || ' :.APMapm오전후'.includes(c))
  );
}

function dayParts(text: string): [number, number, number] | undefined {
  const korean = text.includes('년');
  const numbers: number[] = [];
  const chars = Array.from(text);
  let at = 0;
  while (at < chars.length) {
    const character = chars[at] ?? '';
    if (/[0-9]/.test(character)) {
      if (numbers.length === 3) return undefined;
      let digits = '';
      while (at < chars.length && /[0-9]/.test(chars[at] ?? '')) digits += chars[at++] ?? '';
      const fits =
        numbers.length === 0 ? digits.length === 4 : digits.length >= 1 && digits.length <= 2;
      if (!fits) return undefined;
      numbers.push(Number(digits));
      continue;
    }
    if (numbers.length === 3) {
      const rest = chars
        .slice(at)
        .join('')
        .replace(/^[.일]+/, '');
      return trailingIsTimeOrEnd(rest)
        ? [numbers[0] ?? 0, numbers[1] ?? 0, numbers[2] ?? 0]
        : undefined;
    }
    const separator = korean ? '년월 '.includes(character) : '-./ '.includes(character);
    if (!separator || numbers.length === 0) return undefined;
    at += 1;
  }
  return numbers.length === 3 ? [numbers[0] ?? 0, numbers[1] ?? 0, numbers[2] ?? 0] : undefined;
}

/** A day as `YYYY-MM-DD`: `2026.3.5`, `2026/03/05`, `2026년 3월 5일`, with a time after it or not. */
export function parseDay(text: string): string | undefined {
  const trimmed = text.trim();
  const t = trimmed.indexOf('T');
  const datePart = t === 10 ? trimmed.slice(0, 10) : trimmed;
  const parts = dayParts(datePart);
  if (!parts) return undefined;
  const [year, month, day] = parts;
  if (!isCalendarDate(year, month, day)) return undefined;
  return `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

export function isWebUrl(text: string): boolean {
  const trimmed = text.trim();
  const lower = trimmed.toLowerCase();
  const rest = lower.startsWith('https://')
    ? lower.slice(8)
    : lower.startsWith('http://')
      ? lower.slice(7)
      : undefined;
  return rest !== undefined && rest !== '' && !/\s/u.test(trimmed);
}

export function isEmailAddress(text: string): boolean {
  const trimmed = text.trim();
  const at = trimmed.indexOf('@');
  if (trimmed === '' || at <= 0) return false;
  const [local, host] = [trimmed.slice(0, at), trimmed.slice(at + 1)];
  if (host.includes('@') || /[\s@<>()[\]\\,;:"]/u.test(local)) return false;
  const parts = host.split('.');
  const tld = parts.pop() ?? '';
  return (
    parts.length >= 1 &&
    parts.every((label) => label !== '' && /^[\p{L}\p{N}-]+$/u.test(label)) &&
    Array.from(tld).length >= 2 &&
    /^\p{L}+$/u.test(tld)
  );
}

/** The labels of a multi-select cell: split at `,`, `;` and line breaks, without repeats. */
export function splitChoices(text: string): string[] {
  const choices: string[] = [];
  for (const piece of text.split(/[,;\n]/)) {
    const choice = piece.trim();
    if (choice !== '' && !choices.includes(choice)) choices.push(choice);
  }
  return choices;
}

function headerKey(header: string): string {
  return header.normalize('NFC').trim().toLowerCase();
}

function selectLabels(header: string, values: readonly string[]): string[] | undefined {
  const labels: string[] = [];
  for (const value of values) {
    const label = value.trim();
    if (label.includes('\n') || Array.from(label).length > SELECT_MAX_LABEL_CHARS) return undefined;
    if (!labels.includes(label)) {
      if (labels.length === SELECT_MAX_LABELS) return undefined;
      labels.push(label);
    }
  }
  const repeats = labels.length < values.length;
  return repeats || SELECT_HEADERS.includes(headerKey(header)) ? labels : undefined;
}

export interface InferredKind {
  readonly propertyType: PropertyType;
  readonly options: string[];
}

/** What a column of these values (none empty) is read as. */
export function inferColumn(header: string, values: readonly string[]): InferredKind {
  const plain = (propertyType: PropertyType): InferredKind => ({ propertyType, options: [] });
  if (values.length === 0) return plain('text');
  const all = (fits: (value: string) => boolean): boolean => values.every(fits);
  if (all((value) => parseCheckbox(value) !== undefined)) return plain('checkbox');
  if (all((value) => parseDay(value) !== undefined)) return plain('date');
  if (all((value) => parseNumber(value) !== undefined)) return plain('number');
  if (all(isWebUrl)) return plain('url');
  if (all(isEmailAddress)) return plain('email');
  const options = selectLabels(header, values);
  return options ? { propertyType: 'select', options } : plain('text');
}

/** The column of the cards' titles: one named so, else the first of text, else the first with values. */
export function chooseTitleColumn(
  headers: readonly string[],
  columns: readonly (readonly string[])[],
): number | undefined {
  if (headers.length === 0 && columns.length === 0) return undefined;
  const named = headers.findIndex((header) => TITLE_HEADERS.includes(headerKey(header)));
  if (named !== -1) return named;
  const text = columns.findIndex(
    (values) => values.length > 0 && inferColumn('', values).propertyType === 'text',
  );
  if (text !== -1) return text;
  const filled = columns.findIndex((values) => values.length > 0);
  return filled === -1 ? 0 : filled;
}
