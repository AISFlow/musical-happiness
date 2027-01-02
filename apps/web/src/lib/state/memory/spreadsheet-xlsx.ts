/**
 * The cells of a workbook's sheet as text, for the in-memory backend, as the
 * server reads them (`crates/server/src/file_text/xlsx_structured`): shared
 * and inline strings, booleans as `TRUE`/`FALSE`, and numbers in a date or
 * time format as `YYYY-MM-DD`, `HH:MM[:SS]` or both, in the 1900 or 1904
 * date system. What it unpacks is bounded as the server's budget bounds it.
 */
import { zipEntries } from '../../file-viewer/zip-directory.ts';

import {
  builtinFormat,
  customFormat,
  kindFor,
  type Kind,
  type NumberFormat,
} from './spreadsheet-xlsx-format.ts';
import { trimWhite } from './spreadsheet-cells.ts';
import { Package, readXml, relationships, WorkbookRefusal } from './spreadsheet-xlsx-package.ts';

export { WorkbookRefusal };

export interface WorkbookSheet {
  readonly sheets: string[];
  readonly selected: string;
  /** The rows with a cell, by the number the sheet gives them. */
  readonly rows: { number: number; cells: string[] }[];
  readonly formulas: number;
  /** The visible sheets before it past a bound of their own, passed over for it. */
  readonly passedOver: string[];
}

export interface WorkbookBounds {
  readonly unpacked: number;
  readonly sheets: number;
  readonly columns: number;
  readonly rows: number;
  readonly cellBytes: number;
  /** The most bytes of text a sheet's cells hold together. */
  readonly textBytes: number;
}

const MAX_SERIAL_DAY = 2_958_465;

const pad = (value: number): string => String(value).padStart(2, '0');

/** A time as `HH:MM[:SS]`: of a day, or a span of as many hours as it has (`36:00`). */
function clock(seconds: number): string {
  const [hours, minutes, rest] = [
    Math.floor(seconds / 3600),
    Math.floor((seconds % 3600) / 60),
    seconds % 60,
  ];
  return rest === 0
    ? `${pad(hours)}:${pad(minutes)}`
    : `${pad(hours)}:${pad(minutes)}:${pad(rest)}`;
}

function serialDay(value: number, date1904: boolean): string | undefined {
  const days = Math.trunc(value);
  let start: number;
  if (date1904) start = Date.UTC(1904, 0, 1);
  else if (days <= 0) return undefined;
  else if (days === 60) return '1900-02-29';
  else start = days < 60 ? Date.UTC(1899, 11, 31) : Date.UTC(1899, 11, 30);
  const day = new Date(start + days * 86_400_000);
  return `${String(day.getUTCFullYear()).padStart(4, '0')}-${pad(day.getUTCMonth() + 1)}-${pad(day.getUTCDate())}`;
}

/**
 * A number as a spreadsheet shows it, to the 15 significant digits it keeps
 * (`0.30000000000000004` is `0.3`): the digits of its shortest form rounded half
 * up, as the server rounds them. As written where that changes nothing, for a
 * whole number (an ID of 16 digits keeps its last), and where the rounded form
 * would take an exponent (below 1e-6, from 1e21).
 */
function shownNumber(raw: string): string {
  const value = Number(raw);
  if (!Number.isFinite(value) || Number.isInteger(value)) return raw;
  const [mantissa = '', exponent = ''] = Math.abs(value).toExponential().split('e');
  const digits = mantissa.replace('.', '');
  if (digits.length <= 15) return raw;
  const kept = Number(digits.slice(0, 15)) + (Number(digits[15]) >= 5 ? 1 : 0);
  const rounded = Number(`${value < 0 ? '-' : ''}${kept}e${Number(exponent) - 14}`);
  const magnitude = Math.abs(rounded);
  if (magnitude < 1e-6 || magnitude >= 1e21) return raw;
  return String(rounded);
}

function numberText(raw: string, kind: Kind, date1904: boolean): string {
  if (raw === '') return raw;
  if (kind === 'number') return shownNumber(raw);
  const value = Number(raw);
  if (!Number.isFinite(value) || value < 0 || value > MAX_SERIAL_DAY) return raw;
  if (kind === 'elapsed') return clock(Math.round(value * 86_400));
  const seconds = Math.min(Math.round((value - Math.trunc(value)) * 86_400), 86_399);
  if (kind === 'time') return clock(seconds);
  const day = serialDay(value, date1904);
  if (day === undefined) return raw;
  return kind === 'dateTime' ? `${day} ${clock(seconds)}` : day;
}

interface Context {
  readonly shared: string[];
  readonly formats: NumberFormat[];
  readonly date1904: boolean;
}

async function sharedStrings(pkg: Package, part: string | undefined): Promise<string[]> {
  const text = part === undefined ? undefined : await pkg.part(part);
  const strings: string[] = [];
  if (text === undefined) return strings;
  let [current, inText, phonetic] = ['', false, 0];
  readXml(
    text,
    (tag) => {
      if (tag === 'si') current = '';
      else if (tag === 't') inText = true;
      else if (tag === 'rPh') phonetic += 1;
    },
    (tag) => {
      if (tag === 'si') strings.push(current);
      else if (tag === 't') inText = false;
      else if (tag === 'rPh') phonetic -= 1;
    },
    (piece) => {
      if (inText && phonetic === 0) current += piece;
    },
  );
  return strings;
}

async function numberFormats(pkg: Package, part: string | undefined): Promise<NumberFormat[]> {
  const text = part === undefined ? undefined : await pkg.part(part);
  const formats: NumberFormat[] = [];
  if (text === undefined) return formats;
  const own = new Map<number, string>();
  let inCellXfs = false;
  readXml(
    text,
    (tag, attributes) => {
      if (tag === 'numFmt') own.set(Number(attributes.numFmtId), attributes.formatCode ?? '');
      else if (tag === 'cellXfs') inCellXfs = true;
      else if (tag === 'xf' && inCellXfs) {
        const id = Number(attributes.numFmtId ?? '0');
        const code = own.get(id);
        formats.push(code === undefined ? builtinFormat(id) : customFormat(code));
      }
    },
    (tag) => {
      if (tag === 'cellXfs') inCellXfs = false;
    },
  );
  return formats;
}

function columnOf(reference: string): number | undefined {
  const letters = /^([A-Z]{1,3})[0-9]*$/.exec(reference.toUpperCase())?.[1];
  if (!letters) return undefined;
  return (
    Array.from(letters).reduce((index, letter) => index * 26 + letter.charCodeAt(0) - 64, 0) - 1
  );
}

function readSheet(
  text: string,
  context: Context,
  bounds: WorkbookBounds,
): WorkbookSheet['rows'] & { formulas?: number } {
  const rows: { number: number; cells: string[] }[] & { formulas?: number } = [];
  let row: { number: number; cells: string[] } | undefined;
  let cell:
    { column: number; type: string; style: number; text: string; formula: boolean } | undefined;
  let [reading, phonetic, nextRow, nextColumn, formulas, textBytes] = [false, 0, 1, 0, 0, 0];
  const encoder = new TextEncoder();
  readXml(
    text,
    (tag, attributes) => {
      if (tag === 'row') {
        const number = Number(attributes.r ?? nextRow);
        row = { number, cells: [] };
        [nextRow, nextColumn] = [number + 1, 0];
      } else if (tag === 'c' && row) {
        const column = attributes.r === undefined ? nextColumn : columnOf(attributes.r);
        if (column === undefined) throw new WorkbookRefusal('unreadable');
        nextColumn = column + 1;
        cell = {
          column,
          type: attributes.t ?? 'n',
          style: Number(attributes.s ?? 0),
          text: '',
          formula: false,
        };
      } else if (tag === 'f' && cell) cell.formula = true;
      else if ((tag === 'v' || tag === 't') && cell) reading = true;
      else if (tag === 'rPh') phonetic += 1;
    },
    (tag) => {
      if (tag === 'v' || tag === 't') reading = false;
      else if (tag === 'rPh') phonetic -= 1;
      else if (tag === 'c' && cell && row) {
        const shown = cellText(cell, context);
        if (shown === undefined) throw new WorkbookRefusal('unreadable');
        if (cell.formula) formulas += 1;
        if (trimWhite(shown) !== '') {
          if (cell.column >= bounds.columns) throw new WorkbookRefusal('tooLarge');
          const size = encoder.encode(shown).byteLength;
          textBytes += size;
          if (size > bounds.cellBytes || textBytes > bounds.textBytes)
            throw new WorkbookRefusal('tooLarge');
          while (row.cells.length < cell.column) row.cells.push('');
          row.cells[cell.column] = shown;
        }
        cell = undefined;
      } else if (tag === 'row' && row) {
        if (row.cells.length > 0) {
          // The header and `bounds.rows` rows below it.
          if (rows.length > bounds.rows) throw new WorkbookRefusal('tooLarge');
          rows.push(row);
        }
        row = undefined;
      }
    },
    (piece) => {
      if (reading && cell && phonetic === 0) cell.text += piece;
    },
  );
  rows.formulas = formulas;
  return rows;
}

/**
 * Text with OOXML's `_xHHHH_` escapes undone in one pass (`_x000D_` is a
 * carriage return, `_x005F_` an underscore); an escape of a surrogate stays.
 */
function unescapeText(text: string): string {
  if (!text.includes('_x')) return text;
  return text.replace(/_x([0-9A-Fa-f]{4})_/g, (escape, hex: string) => {
    const code = Number.parseInt(hex, 16);
    return code >= 0xd800 && code <= 0xdfff ? escape : String.fromCharCode(code);
  });
}

/** The text a cell shows; none for a shared string it names that is not there. */
function cellText(
  cell: { type: string; style: number; text: string },
  context: Context,
): string | undefined {
  const raw = cell.text;
  switch (cell.type) {
    case 's': {
      const index = trimWhite(raw);
      if (index === '') return '';
      const shared = /^\+?[0-9]+$/.test(index) ? context.shared[Number(index)] : undefined;
      return shared === undefined ? undefined : unescapeText(shared);
    }
    case 'b':
      return trimWhite(raw) === ''
        ? ''
        : trimWhite(raw) === '1' || trimWhite(raw) === 'true'
          ? 'TRUE'
          : 'FALSE';
    case 'inlineStr':
    case 'str':
      return unescapeText(raw);
    case 'e':
    case 'd':
      return raw;
    default: {
      const number = trimWhite(raw);
      const format = context.formats[cell.style];
      return numberText(number, format ? kindFor(format, number) : 'number', context.date1904);
    }
  }
}

/**
 * Whether a sheet has something in it once a reader leaves out the control
 * characters and the byte order marks its cells hold, as the server asks: a
 * sheet of nothing else is passed over as one with no cells is.
 */
function hasSomething(rows: readonly { cells: readonly string[] }[]): boolean {
  const nothing = /^[\p{Cc}\p{White_Space}\uFEFF]*$/u;
  return rows.some((row) => row.cells.some((cell) => !nothing.test(cell)));
}

/** The sheet `asked` of the workbook, or its first visible sheet with something in it. */
export async function readWorkbook(
  bytes: Uint8Array,
  asked: string | undefined,
  bounds: WorkbookBounds,
): Promise<WorkbookSheet> {
  const entries = zipEntries(bytes);
  if (!entries) throw new WorkbookRefusal('unreadable');
  const pkg = new Package(bytes, entries, bounds.unpacked);
  const office = (await relationships(pkg, '')).byType.get('officeDocument') ?? 'xl/workbook.xml';
  if (!pkg.has(office)) throw new WorkbookRefusal('notWorkbook');
  const workbookText = (await pkg.part(office)) ?? '';
  const links = await relationships(pkg, office);
  const sheets: { name: string; part: string; hidden: boolean }[] = [];
  let date1904 = false;
  let rooted = false;
  readXml(workbookText, (tag, attributes) => {
    // A part whose first element is no `<workbook>` (a `.docx`'s) is no workbook.
    if (!rooted && tag !== 'workbook') throw new WorkbookRefusal('notWorkbook');
    rooted = true;
    if (tag === 'workbookPr')
      date1904 = attributes.date1904 === '1' || attributes.date1904 === 'true';
    if (tag === 'sheet') {
      if (sheets.length === bounds.sheets) throw new WorkbookRefusal('unpacked');
      // A chart sheet, or a link to no worksheet, is no sheet of cells.
      const link = links.byId.get(attributes.id ?? '');
      if (link?.type === 'worksheet')
        sheets.push({
          name: (attributes.name ?? '').normalize('NFC'),
          part: link.part,
          hidden: !!attributes.state && attributes.state !== 'visible',
        });
    }
  });
  const context: Context = {
    shared: await sharedStrings(pkg, links.byType.get('sharedStrings')),
    formats: await numberFormats(pkg, links.byType.get('styles')),
    date1904,
  };
  const names = sheets.map((sheet) => sheet.name);
  const read = async (part: string) => readSheet((await pkg.part(part)) ?? '', context, bounds);
  if (asked !== undefined) {
    const sheet = sheets.find((each) => each.name === asked.normalize('NFC'));
    if (!sheet) throw new WorkbookRefusal('noSheet');
    const rows = await read(sheet.part);
    return {
      sheets: names,
      selected: sheet.name,
      rows,
      formulas: rows.formulas ?? 0,
      passedOver: [],
    };
  }
  const first = sheets[0];
  if (!first) throw new WorkbookRefusal('noSheet');
  // A visible sheet past a bound of its own is passed over for the next that fits.
  const passedOver: string[] = [];
  let bound: WorkbookRefusal | undefined;
  for (const sheet of sheets.filter((each) => !each.hidden)) {
    try {
      const rows = await read(sheet.part);
      if (hasSomething(rows))
        return {
          sheets: names,
          selected: sheet.name,
          rows,
          formulas: rows.formulas ?? 0,
          passedOver,
        };
    } catch (error) {
      if (!(error instanceof WorkbookRefusal) || error.why !== 'tooLarge') throw error;
      passedOver.push(sheet.name);
      bound ??= error;
    }
  }
  if (bound) throw bound;
  // No visible sheet has cells: the first is read, hidden as it may be.
  const rows = first.hidden ? await read(first.part) : [];
  return {
    sheets: names,
    selected: first.name,
    rows,
    formulas: rows.formulas ?? 0,
    passedOver: [],
  };
}
