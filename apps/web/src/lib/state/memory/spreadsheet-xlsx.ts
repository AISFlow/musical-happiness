/**
 * The cells of a workbook's sheet as text, for the in-memory backend, as the
 * server reads them (`crates/server/src/file_text/xlsx_structured`): shared
 * and inline strings, booleans as `TRUE`/`FALSE`, and numbers in a date or
 * time format as `YYYY-MM-DD`, `HH:MM[:SS]` or both, in the 1900 or 1904
 * date system. What it unpacks is bounded as the server's budget bounds it.
 */
import { SaxesParser } from 'saxes';

import { zipEntries, type ZipEntry } from '../../file-viewer/zip-directory.ts';

import { inflateRaw } from './file-versions-diff.ts';

/** Why a workbook is not read; the caller answers each as the server does. */
export class WorkbookRefusal extends Error {
  readonly why: 'unreadable' | 'tooLarge' | 'noSheet';

  constructor(why: 'unreadable' | 'tooLarge' | 'noSheet') {
    super(why);
    this.why = why;
  }
}

export interface WorkbookSheet {
  readonly sheets: string[];
  readonly selected: string;
  /** The rows with a cell, by the number the sheet gives them. */
  readonly rows: { number: number; cells: string[] }[];
  readonly formulas: number;
}

export interface WorkbookBounds {
  readonly unpacked: number;
  readonly sheets: number;
  readonly columns: number;
  readonly rows: number;
  readonly cellBytes: number;
}

type Kind = 'number' | 'date' | 'dateTime' | 'time' | 'elapsed';
const MAX_SERIAL_DAY = 2_958_465;

function builtinKind(id: number): Kind {
  if (
    (id >= 14 && id <= 17) ||
    (id >= 27 && id <= 31) ||
    (id >= 34 && id <= 36) ||
    (id >= 50 && id <= 58)
  ) {
    return 'date';
  }
  if (id === 22) return 'dateTime';
  if (id === 46) return 'elapsed';
  if ((id >= 18 && id <= 21) || id === 32 || id === 33 || id === 45 || id === 47) return 'time';
  return 'number';
}

function customKind(code: string): Kind {
  let tokens = '';
  for (let at = 0; at < code.length; at += 1) {
    const character = code[at] ?? '';
    if (character === '"') {
      const end = code.indexOf('"', at + 1);
      at = end === -1 ? code.length : end;
    } else if ('\\_*'.includes(character)) {
      at += 1;
    } else if (character === '[') {
      const end = code.indexOf(']', at + 1);
      const bracket = code.slice(at + 1, end === -1 ? code.length : end).toLowerCase();
      if (/^[hms]+$/.test(bracket)) return 'elapsed';
      at = end === -1 ? code.length : end;
    } else {
      tokens += character.toLowerCase();
    }
  }
  const clock = /[hs]/.test(tokens);
  if (tokens === 'general') return 'number';
  if (/[yd]/.test(tokens)) return clock ? 'dateTime' : 'date';
  if (clock) return 'time';
  return tokens.includes('m') ? 'date' : 'number';
}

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

function numberText(raw: string, kind: Kind, date1904: boolean): string {
  if (raw === '' || kind === 'number') return raw;
  const value = Number(raw);
  if (!Number.isFinite(value) || value < 0 || value > MAX_SERIAL_DAY) return raw;
  if (kind === 'elapsed') return clock(Math.round(value * 86_400));
  const seconds = Math.min(Math.round((value - Math.trunc(value)) * 86_400), 86_399);
  if (kind === 'time') return clock(seconds);
  const day = serialDay(value, date1904);
  if (day === undefined) return raw;
  return kind === 'dateTime' ? `${day} ${clock(seconds)}` : day;
}

type Open = (name: string, attributes: Record<string, string>) => void;

/** Reads a part's XML; names and attributes by their local names. Throws on what is not XML. */
function readXml(
  text: string,
  open: Open,
  close?: (name: string) => void,
  onText?: (text: string) => void,
): void {
  const parser = new SaxesParser({ position: false });
  const local = (name: string): string => name.slice(name.indexOf(':') + 1);
  parser.on('opentag', (tag) => {
    const attributes: Record<string, string> = {};
    for (const [key, value] of Object.entries(tag.attributes))
      attributes[local(key)] = String(value);
    open(local(tag.name), attributes);
  });
  if (close)
    parser.on('closetag', (tag) => {
      close(local(tag.name));
    });
  if (onText) {
    parser.on('text', onText);
    parser.on('cdata', onText);
  }
  const errors: Error[] = [];
  parser.on('error', (error) => {
    errors.push(error);
  });
  parser.write(text);
  if (errors.length === 0) parser.close();
  if (errors.length > 0) throw new WorkbookRefusal('unreadable');
}

class Package {
  readonly #bytes: Uint8Array;
  readonly #entries: Map<string, ZipEntry>;
  #budget: number;

  constructor(bytes: Uint8Array, entries: ZipEntry[], budget: number) {
    this.#bytes = bytes;
    this.#entries = new Map(entries.map((entry) => [entry.name, entry]));
    this.#budget = budget;
  }

  async part(name: string): Promise<string | undefined> {
    const entry = this.#entries.get(name);
    if (!entry) return undefined;
    if (entry.flags & 1) throw new WorkbookRefusal('unreadable');
    const view = new DataView(this.#bytes.buffer, this.#bytes.byteOffset, this.#bytes.byteLength);
    const at = entry.offset;
    if (at + 30 > this.#bytes.byteLength) throw new WorkbookRefusal('unreadable');
    const start = at + 30 + view.getUint16(at + 26, true) + view.getUint16(at + 28, true);
    const packed = this.#bytes.subarray(start, start + entry.compressedSize);
    let plain: Uint8Array | undefined;
    if (entry.method === 0) plain = packed.byteLength <= this.#budget ? packed : undefined;
    else if (entry.method === 8) plain = await inflateRaw(packed, this.#budget);
    else throw new WorkbookRefusal('unreadable');
    if (!plain)
      throw new WorkbookRefusal(
        entry.method === 8 && packed.byteLength > 0 ? 'tooLarge' : 'unreadable',
      );
    this.#budget -= plain.byteLength;
    return new TextDecoder().decode(plain);
  }
}

function resolve(base: string, target: string): string {
  if (target.startsWith('/')) return target.slice(1);
  const parts = base.split('/').slice(0, -1);
  for (const piece of target.split('/')) {
    if (piece === '..') parts.pop();
    else if (piece !== '.' && piece !== '') parts.push(piece);
  }
  return parts.join('/');
}

/** The parts the part `of` links to, by identifier, and by type the first of each. */
async function relationships(
  pkg: Package,
  of: string,
): Promise<{ byId: Map<string, string>; byType: Map<string, string> }> {
  const slash = of.lastIndexOf('/');
  const name = `${of.slice(0, slash + 1)}_rels/${of.slice(slash + 1)}.rels`;
  const [byId, byType] = [new Map<string, string>(), new Map<string, string>()];
  const text = await pkg.part(name);
  if (text !== undefined) {
    readXml(text, (tag, attributes) => {
      if (tag !== 'Relationship' || !attributes.Id || !attributes.Target) return;
      const part = resolve(of, attributes.Target);
      const type = (attributes.Type ?? '').split('/').at(-1) ?? '';
      byId.set(attributes.Id, part);
      if (!byType.has(type)) byType.set(type, part);
    });
  }
  return { byId, byType };
}

interface Context {
  readonly shared: string[];
  readonly kinds: Kind[];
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

async function numberKinds(pkg: Package, part: string | undefined): Promise<Kind[]> {
  const text = part === undefined ? undefined : await pkg.part(part);
  const kinds: Kind[] = [];
  if (text === undefined) return kinds;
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
        kinds.push(code === undefined ? builtinKind(id) : customKind(code));
      }
    },
    (tag) => {
      if (tag === 'cellXfs') inCellXfs = false;
    },
  );
  return kinds;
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
  let [reading, phonetic, nextRow, nextColumn, formulas] = [false, 0, 1, 0, 0];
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
        if (new TextEncoder().encode(shown).byteLength > bounds.cellBytes)
          throw new WorkbookRefusal('tooLarge');
        if (cell.formula) formulas += 1;
        if (shown.trim() !== '') {
          if (cell.column >= bounds.columns) throw new WorkbookRefusal('tooLarge');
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

function cellText(cell: { type: string; style: number; text: string }, context: Context): string {
  const raw = cell.text;
  switch (cell.type) {
    case 's':
      return raw.trim() === '' ? '' : unescapeText(context.shared[Number(raw.trim())] ?? '');
    case 'b':
      return raw.trim() === ''
        ? ''
        : raw.trim() === '1' || raw.trim() === 'true'
          ? 'TRUE'
          : 'FALSE';
    case 'inlineStr':
    case 'str':
      return unescapeText(raw);
    case 'e':
    case 'd':
      return raw;
    default:
      return numberText(raw.trim(), context.kinds[cell.style] ?? 'number', context.date1904);
  }
}

/** The sheet `asked` of the workbook, or its first visible sheet with cells. */
export async function readWorkbook(
  bytes: Uint8Array,
  asked: string | undefined,
  bounds: WorkbookBounds,
): Promise<WorkbookSheet> {
  const entries = zipEntries(bytes);
  if (!entries) throw new WorkbookRefusal('unreadable');
  const pkg = new Package(bytes, entries, bounds.unpacked);
  const office = (await relationships(pkg, '')).byType.get('officeDocument') ?? 'xl/workbook.xml';
  const workbookText = await pkg.part(office);
  if (workbookText === undefined) throw new WorkbookRefusal('unreadable');
  const links = await relationships(pkg, office);
  const sheets: { name: string; part: string; hidden: boolean }[] = [];
  let date1904 = false;
  readXml(workbookText, (tag, attributes) => {
    if (tag === 'workbookPr')
      date1904 = attributes.date1904 === '1' || attributes.date1904 === 'true';
    if (tag === 'sheet') {
      if (sheets.length === bounds.sheets) throw new WorkbookRefusal('tooLarge');
      const part = links.byId.get(attributes.id ?? '');
      if (part)
        sheets.push({
          name: (attributes.name ?? '').normalize('NFC'),
          part,
          hidden: !!attributes.state && attributes.state !== 'visible',
        });
    }
  });
  const context: Context = {
    shared: await sharedStrings(pkg, links.byType.get('sharedStrings')),
    kinds: await numberKinds(pkg, links.byType.get('styles')),
    date1904,
  };
  const names = sheets.map((sheet) => sheet.name);
  const read = async (part: string) => readSheet((await pkg.part(part)) ?? '', context, bounds);
  if (asked !== undefined) {
    const sheet = sheets.find((each) => each.name === asked.normalize('NFC'));
    if (!sheet) throw new WorkbookRefusal('noSheet');
    const rows = await read(sheet.part);
    return { sheets: names, selected: sheet.name, rows, formulas: rows.formulas ?? 0 };
  }
  for (const sheet of sheets.filter((each) => !each.hidden)) {
    const rows = await read(sheet.part);
    if (rows.length > 0)
      return { sheets: names, selected: sheet.name, rows, formulas: rows.formulas ?? 0 };
  }
  return { sheets: names, selected: names[0] ?? '', rows: [], formulas: 0 };
}
