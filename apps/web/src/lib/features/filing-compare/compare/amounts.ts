/**
 * Amounts as filings write them, read and written again without the
 * reader's locale: `1,234`, `1,234.5`, `$ 1,284.6`, `₩1,234`, a negative in
 * parentheses `(1,234)`, after a triangle `△1,234` (as Korean statements
 * write it) or a minus, a dash alone for nothing (`-`, `—`), a percentage.
 * A year (`2026`) and a note's number (`14`, `5,6`) are no amount.
 */

/** An amount read from a cell. */
export interface Amount {
  value: number;
  /** The digits after its point. */
  decimals: number;
  percent: boolean;
}

const DASHES = /^[-–—−]$/;
const AMOUNT =
  /^([△▲(−–-])?\s*(?:[$₩€£¥]|US\$|KRW|USD)?\s*([△▲(−–-])?\s*(\d{1,3}(?:,\d{3})+|\d+)(?:\.(\d+))?\s*\)?\s*(%|원|천원|백만원|억원)?$/i;
/** A cell that is the numbers of notes it refers to: `14`, `5,6`, `3, 12`. */
const NOTE_NUMBERS = /^\d{1,2}(?:\s*,\s*\d{1,2})*$/;
const YEAR = /^(?:19|20)\d{2}$/;
/** No cell longer holds an amount: and `AMOUNT` is never tried on a long run of spaces. */
const LONGEST_AMOUNT = 40;

/** The amount a cell holds; undefined for a cell that holds none, a year, or notes' numbers. */
export function amountOf(cell: string): Amount | undefined {
  const text = cell.trim();
  if (text.length > LONGEST_AMOUNT) return undefined;
  if (DASHES.test(text)) return { value: 0, decimals: 0, percent: false };
  if (NOTE_NUMBERS.test(text) || YEAR.test(text)) return undefined;
  const found = AMOUNT.exec(text);
  if (!found) return undefined;
  const sign = found[1] ?? found[2];
  const digits = (found[3] ?? '').replaceAll(',', '');
  const fraction = found[4] ?? '';
  const magnitude = Number(`${digits}${fraction ? `.${fraction}` : ''}`);
  if (!Number.isFinite(magnitude)) return undefined;
  const negative = sign !== undefined;
  return {
    value: negative ? -magnitude : magnitude,
    decimals: fraction.length,
    percent: found[5] === '%',
  };
}

/** `value` with its thousands parted by commas, `decimals` digits after the point. */
export function formatAmount(value: number, decimals: number): string {
  const fixed = Math.abs(value).toFixed(Math.min(decimals, 6));
  const [whole = '0', fraction] = fixed.split('.');
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  const sign = value < 0 && Number(fixed) !== 0 ? '-' : '';
  return `${sign}${grouped}${fraction ? `.${fraction}` : ''}`;
}

/** A change with its sign: `+12.5`, `-3`, `0`. */
export function formatChange(value: number, decimals: number): string {
  const text = formatAmount(value, decimals);
  return value > 0 && Number(Math.abs(value).toFixed(Math.min(decimals, 6))) !== 0
    ? `+${text}`
    : text;
}

/** The change in percent of `before`, one digit after the point; undefined from nothing. */
export function percentChange(before: number, after: number): number | undefined {
  if (before === 0) return undefined;
  return ((after - before) / Math.abs(before)) * 100;
}
