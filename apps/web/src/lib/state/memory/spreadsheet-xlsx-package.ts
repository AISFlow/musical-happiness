/**
 * The parts of a workbook's package, for the in-memory backend (`spreadsheet-xlsx.ts`): unpacked
 * within the budget of the whole workbook, their XML read, and the links from one to others.
 */
import { SaxesParser } from 'saxes';

import type { ZipEntry } from '../../file-viewer/zip-directory.ts';

import { inflateRawWithin } from './file-versions-diff.ts';

/**
 * Why a workbook is not read; the caller answers each as the server does.
 * `notWorkbook` is a sound ZIP archive with no workbook in it (a `.docx`);
 * `tooLarge` a bound of one sheet, which another may keep; `unpacked` the
 * budget of the whole workbook.
 */
type Refused = 'unreadable' | 'tooLarge' | 'unpacked' | 'noSheet' | 'notWorkbook';

export class WorkbookRefusal extends Error {
  readonly why: Refused;

  constructor(why: Refused) {
    super(why);
    this.why = why;
  }
}

type Open = (name: string, attributes: Record<string, string>) => void;

/** Reads a part's XML; names and attributes by their local names. Throws on what is not XML. */
export function readXml(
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

export class Package {
  readonly #bytes: Uint8Array;
  readonly #entries: Map<string, ZipEntry>;
  #budget: number;

  constructor(bytes: Uint8Array, entries: ZipEntry[], budget: number) {
    this.#bytes = bytes;
    this.#entries = new Map(entries.map((entry) => [entry.name, entry]));
    this.#budget = budget;
  }

  has(name: string): boolean {
    return this.#entries.has(name);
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
    if (entry.method !== 0 && entry.method !== 8) throw new WorkbookRefusal('unreadable');
    // Past the budget is too large; a stream that is no DEFLATE is corrupt.
    const plain = entry.method === 0 ? packed : await inflateRawWithin(packed, this.#budget);
    if (plain === 'corrupt') throw new WorkbookRefusal('unreadable');
    if (plain === 'tooLarge' || plain.byteLength > this.#budget)
      throw new WorkbookRefusal('unpacked');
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

/**
 * The parts the part `of` links to, by identifier with the type of the link,
 * and by type the first of each.
 */
export async function relationships(
  pkg: Package,
  of: string,
): Promise<{ byId: Map<string, { part: string; type: string }>; byType: Map<string, string> }> {
  const slash = of.lastIndexOf('/');
  const name = `${of.slice(0, slash + 1)}_rels/${of.slice(slash + 1)}.rels`;
  const byId = new Map<string, { part: string; type: string }>();
  const byType = new Map<string, string>();
  const text = await pkg.part(name);
  if (text !== undefined) {
    readXml(text, (tag, attributes) => {
      if (tag !== 'Relationship' || !attributes.Id || !attributes.Target) return;
      const part = resolve(of, attributes.Target);
      const type = (attributes.Type ?? '').split('/').at(-1) ?? '';
      byId.set(attributes.Id, { part, type });
      if (!byType.has(type)) byType.set(type, part);
    });
  }
  return { byId, byType };
}
