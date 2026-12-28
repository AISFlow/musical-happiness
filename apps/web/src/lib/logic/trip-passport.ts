/**
 * A trip's passport: the trip as one HTML file to print or to keep on a phone without a
 * connection. What it may tell is decided first (`withinLimits`), then its notes are read
 * into plain lines (`noteLines`), and the words are written into a page that asks for
 * nothing and runs nothing: what people wrote is text in it (`escapeXml`), a link is one of
 * the web (`icsUrl`), and its own policy refuses a script, a request and a form wherever
 * the file is opened.
 */
import { icsUrl } from './ics.ts';
import { parseLocationText } from './trip-location.ts';
import { trimSeparators } from './trip-places.ts';
import type { NotePlace, SharedTripSnapshot } from './trip-wire.ts';
import { escapeXml } from './xml.ts';

/** Which parts of a trip a passport may tell. */
export interface PassportLimits {
  /** The budget, the expenses and the settlement. */
  money: boolean;
  /** The overview, the places it names, the memos of the expenses, and every file attached. */
  privateNotes: boolean;
}

type LimitedTrip = Pick<
  SharedTripSnapshot,
  'settings' | 'settlement' | 'expenses' | 'notes' | 'extractedPlaces'
>;

/**
 * What a companions' link lets out. The server leaves the rest out of its answer; it is
 * held here too, as the file goes on to where nobody can take it back.
 */
export function linkLimits(trip: Pick<LimitedTrip, 'settings' | 'settlement'>): PassportLimits {
  return {
    money: !trip.settings.shareHideExpenses && Boolean(trip.settlement),
    privateNotes: !trip.settings.shareHideSensitiveNotes,
  };
}

/** A node of a body as it is stored (ProseMirror JSON). */
interface BodyNode {
  readonly type?: string;
  readonly text?: string;
  readonly attrs?: Readonly<Record<string, unknown>>;
  readonly marks?: readonly BodyNode[];
  readonly content?: readonly BodyNode[];
}

/** A body without its files and pictures. */
function withoutFiles<T extends BodyNode>(node: T): T {
  if (!node.content) return node;
  const kept = node.content.filter(({ type }) => type !== 'file' && type !== 'image');
  return { ...node, content: kept.map(withoutFiles) };
}

/** The trip without what `limits` leave out. */
export function withinLimits<T extends LimitedTrip>(trip: T, limits: PassportLimits): T {
  const told = <Of extends { sectionKind: string }>(all: readonly Of[]): Of[] =>
    all.filter((one) => limits.privateNotes || one.sectionKind !== 'overview');
  const money = limits.money && Boolean(trip.settlement);
  return {
    ...trip,
    notes: told(trip.notes).map((note) =>
      limits.privateNotes || !note.body ? note : { ...note, body: withoutFiles(note.body) },
    ),
    extractedPlaces: told(trip.extractedPlaces),
    settlement: money ? trip.settlement : null,
    settings: money
      ? trip.settings
      : { ...trip.settings, budgetHomeMinor: null, exchangeRates: {} },
    expenses: !money
      ? []
      : limits.privateNotes
        ? trip.expenses
        : trip.expenses.map((expense) => ({ ...expense, notes: '', fileIds: [] })),
  };
}

/** A line of a note: its words, what stands before them (`•`, `2.`, `☑`), and how deep it is. */
export interface NoteLine {
  kind: 'heading' | 'text' | 'code';
  mark: string;
  text: string;
  depth: number;
}

/** The blocks that are a line each, numbered as `NotePlace.line` counts them (`trip-places.ts`). */
const LINE_KINDS: Readonly<Record<string, NoteLine['kind']>> = {
  paragraph: 'text',
  heading: 'heading',
  codeBlock: 'code',
  detailsSummary: 'text',
};
const textOf = (value: unknown): string => (typeof value === 'string' ? value : '');

/** Whether a line says nothing but its one place, which the schedule has: a time, a name, where it is. */
function saysOnlyPlace(text: string, places: readonly NotePlace[]): boolean {
  const [place] = places;
  if (!place || places.length > 1) return false;
  const link = /https?:\/\/\S+/.exec(text)?.[0] ?? '';
  const isMap = link !== '' && parseLocationText(link) !== undefined;
  const rest = trimSeparators(
    [/^\s*\d{1,2}:\d{2}/, place.label, isMap ? link : ''].reduce<string>(
      (left, part) => left.replace(part, ''),
      text,
    ),
  );
  return rest === '' || (!rest.includes('://') && parseLocationText(rest) !== undefined);
}

const hrefOf = ({ marks }: BodyNode): string =>
  textOf(marks?.find((mark) => mark.type === 'link')?.attrs?.href);

/** `nodes` with the neighbouring texts of one link as one: a part of its words may be bold. */
function wholeLinks(nodes: readonly BodyNode[]): BodyNode[] {
  const whole: BodyNode[] = [];
  for (const node of nodes) {
    const last = whole.at(-1);
    if (last?.type === 'text' && node.type === 'text' && hrefOf(last) === hrefOf(node)) {
      whole[whole.length - 1] = { ...last, text: textOf(last.text) + textOf(node.text) };
    } else whole.push(node);
  }
  return whole;
}

const MAIL = /^mailto:([^\s@?]+(?:@[^\s@?]+)+)(?:\?|$)/i;

/**
 * A text with where its link goes, a page or a mail address, unless it says so itself: on
 * paper nothing can be pressed. Not the link of a place, where `placed`: the schedule has that.
 */
function linkedText(node: BodyNode, placed = false): string {
  const text = textOf(node.text);
  const href = hrefOf(node);
  const mail = MAIL.exec(href)?.[1];
  if (mail) return text.includes(mail) ? text : `${text} (${mail})`;
  const page = icsUrl(href);
  if (!page || text.includes('://') || (placed && parseLocationText(page))) return text;
  return `${text} (${page})`;
}

/** The title of a bookmark with its address, or the one of them it has. */
function bookmarkText({ title, url }: Readonly<Record<string, unknown>>): string {
  const [name, address] = [textOf(title).trim(), textOf(url).trim()];
  return name && address ? `${name} (${address})` : name || address;
}

const TASK = { open: '☐', done: '☑' } as const;

/** What stands before the item at `index` of a list. */
function markOf(list: BodyNode, item: BodyNode, index: number): string {
  if (list.type === 'taskList') return item.attrs?.checked === true ? TASK.done : TASK.open;
  return list.type === 'orderedList' ? `${String(Number(list.attrs?.start ?? 1) + index)}.` : '•';
}

/**
 * A note's body as lines to read. A line that only names a place of `places` is left out,
 * as the schedule has it; one that says more stays whole, and so does a task. A person
 * `nameOf` does not know is left out: their identifier says nothing to a reader.
 */
export function noteLines(
  body: unknown,
  nameOf: (userId: string) => string | undefined,
  places: readonly NotePlace[] = [],
): NoteLine[] {
  const lines: NoteLine[] = [];
  let at = 0;
  const wordsOf = (node: BodyNode): string => {
    const { type, attrs } = node;
    if (type === 'text') return linkedText(node);
    if (type === 'hardBreak') return '\n';
    if (type === 'inlineMath' || type === 'blockMath') return textOf(attrs?.latex);
    if (type === 'bookmarkCard') return bookmarkText(attrs ?? {});
    const name = type === 'mention' ? nameOf(textOf(attrs?.userId)) : undefined;
    return name ? `@${name}` : '';
  };
  const put = (line: NoteLine): void => {
    const text = line.text.trim();
    if (text) lines.push({ ...line, text });
  };
  const read = (nodes: readonly BodyNode[], depth: number, mark: string): void => {
    let left = mark;
    for (const node of nodes) {
      const kind = LINE_KINDS[node.type ?? ''];
      const inside = node.content ?? [];
      if (kind) {
        const words = wholeLinks(inside);
        const text = words.map(wordsOf).join('');
        const unlinked = words
          .map((one) => (one.type === 'text' ? linkedText(one, true) : wordsOf(one)))
          .join('');
        const named = places.filter((place) => place.line === at);
        at += 1;
        const task = left === TASK.open || left === TASK.done;
        if (task || !saysOnlyPlace(unlinked, named)) put({ kind, mark: left, text, depth });
      } else if (node.type === 'blockMath' || node.type === 'bookmarkCard') {
        const code = node.type === 'blockMath';
        put({ kind: code ? 'code' : 'text', mark: left, text: wordsOf(node), depth });
      } else if (node.type === 'tableRow') {
        const from = lines.length;
        const cells = inside.map((cell) => {
          read([cell], 0, '');
          return lines.splice(from).map((line) => line.text);
        });
        put({
          kind: 'text',
          mark: left,
          text: cells.map((cell) => cell.join(' ')).join(' | '),
          depth,
        });
      } else if (['bulletList', 'orderedList', 'taskList'].includes(node.type ?? '')) {
        for (const [index, item] of inside.entries()) {
          read(item.content ?? [], depth + 1, markOf(node, item, index));
        }
      } else {
        read(inside, depth, left);
      }
      // A mark stands before the first line of its item only.
      left = '';
    }
  };
  if (body && typeof body === 'object') read([body], 0, '');
  return lines;
}

/** The ids of the files and pictures in a note's body, each once. */
export function bodyFiles(body: unknown): string[] {
  const found = new Set<string>();
  const read = ({ type, attrs, content }: BodyNode): void => {
    if (type === 'file' || type === 'image') found.add(textOf(attrs?.fileId));
    content?.forEach(read);
  };
  if (body && typeof body === 'object') read(body);
  found.delete('');
  return [...found];
}

/** A stop of a day: its number on the map, its clock, its name, where it is, and the way to it. */
export interface PassportStop {
  number: number;
  time: string;
  name: string;
  where: string;
  url: string | undefined;
  leg: string;
}

export type PassportPart =
  | { kind: 'table'; heads: readonly string[]; rows: readonly (readonly string[])[] }
  | { kind: 'stops'; stops: readonly PassportStop[] }
  | { kind: 'lines'; lines: readonly NoteLine[] }
  | { kind: 'text'; text: string };

export interface PassportSection {
  level: 2 | 3;
  heading: string;
  /** Said small beside the heading: a day's date and way. */
  aside?: string;
  parts: readonly PassportPart[];
}

/** A passport in words, each already in the reader's language. */
export interface Passport {
  language: string;
  title: string;
  facts: readonly (readonly [name: string, value: string])[];
  sections: readonly PassportSection[];
}

const POLICY = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

/** Drawn in the ink and on the paper of whoever opens it (`CanvasText`, `Canvas`), and shades of them. */
const STYLE = `
:root { --muted: color-mix(in srgb, CanvasText 72%, Canvas); --rule: color-mix(in srgb, CanvasText 45%, Canvas); --tint: color-mix(in srgb, CanvasText 6%, Canvas); }
@page { size: A4; margin: 15mm; @bottom-center { content: counter(page) " / " counter(pages); font-size: 8.5pt; } }
* { box-sizing: border-box; }
body { margin: 0 auto; padding: 1.5rem 1rem; max-width: 46rem; color: CanvasText; background: Canvas; font: 10.5pt/1.5 system-ui, "Helvetica Neue", Arial, "Noto Sans KR", "Malgun Gothic", sans-serif; overflow-wrap: anywhere; }
h1 { margin: 0 0 .5rem; font-size: 20pt; line-height: 1.25; }
h2 { margin: 1.75rem 0 .5rem; padding-bottom: .2rem; border-bottom: 1.5pt solid CanvasText; font-size: 13pt; }
h3 { margin: 1.1rem 0 .35rem; font-size: 11pt; }
h2 small, h3 small, .leg, .where { color: var(--muted); font-size: 9pt; font-weight: 400; }
p { margin: 0 0 .35rem; white-space: pre-wrap; }
a { color: inherit; }
dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: .15rem 1rem; margin: 0 0 .5rem; }
dt { color: var(--muted); }
dd { margin: 0; }
table { width: 100%; margin: 0 0 .5rem; border-collapse: collapse; }
th, td { padding: .3rem .45rem; border: .5pt solid var(--rule); text-align: left; vertical-align: top; }
th { background: var(--tint); font-size: 9pt; }
ol { margin: 0 0 .5rem; padding: 0; list-style: none; }
.stop { display: grid; grid-template-columns: 1.6rem 3.2rem minmax(0, 1fr); gap: .1rem .4rem; padding: .2rem 0; }
.number { font-weight: 700; }
.stop > .where { grid-column: 3; }
.leg { padding-left: 2rem; }
.line { display: flex; gap: .4rem; }
.d1 { margin-left: .5rem; } .d2 { margin-left: 1.75rem; } .d3 { margin-left: 3rem; }
.heading { font-weight: 700; }
.code { font-family: ui-monospace, Menlo, Consolas, monospace; font-size: 9.5pt; }
@media (max-width: 30rem) { dl { grid-template-columns: minmax(0, 1fr); gap: 0; } dd { margin-bottom: .35rem; } }
@media print {
  body { padding: 0; max-width: none; print-color-adjust: exact; -webkit-print-color-adjust: exact; }
  h1, h2, h3, .leg { break-after: avoid; }
  .stop, .line, tr { break-inside: avoid; }
  thead { display: table-header-group; }
}
`;

function stopHtml(stop: PassportStop): string {
  const url = icsUrl(stop.url);
  const where = escapeXml(stop.where);
  const link = `<a href="${escapeXml(url ?? '')}" target="_blank" rel="noopener noreferrer">${where}</a>`;
  return [
    stop.leg && `<li class="leg">↓ ${escapeXml(stop.leg)}</li>`,
    `<li class="stop"><span class="number">${escapeXml(String(stop.number))}</span>`,
    `<span>${escapeXml(stop.time)}</span><strong>${escapeXml(stop.name)}</strong>`,
    `<span class="where">${url ? link : where}</span></li>`,
  ].join('');
}

function lineHtml({ kind, mark, text, depth }: NoteLine): string {
  const words = `<p class="${kind}">${escapeXml(text)}</p>`;
  return `<div class="line d${String(Math.min(depth, 3))}">${mark && `<span>${escapeXml(mark)}</span>`}${words}</div>`;
}

const factsHtml = (facts: Passport['facts']): string =>
  `<dl>${facts.map(([name, value]) => `<dt>${escapeXml(name)}</dt><dd>${escapeXml(value)}</dd>`).join('')}</dl>`;

function partHtml(part: PassportPart): string {
  switch (part.kind) {
    case 'text':
      return `<p>${escapeXml(part.text)}</p>`;
    case 'stops':
      return `<ol>${part.stops.map(stopHtml).join('\n')}</ol>`;
    case 'lines':
      return part.lines.map(lineHtml).join('\n');
    case 'table': {
      const heads = part.heads.map((head) => `<th scope="col">${escapeXml(head)}</th>`).join('');
      const rows = part.rows.map(
        (row) => `<tr>${row.map((cell) => `<td>${escapeXml(cell)}</td>`).join('')}</tr>`,
      );
      return `<table><thead><tr>${heads}</tr></thead><tbody>${rows.join('\n')}</tbody></table>`;
    }
  }
}

function sectionHtml({ level, heading, aside, parts }: PassportSection): string {
  const tag = `h${String(level)}`;
  const small = aside ? ` <small>${escapeXml(aside)}</small>` : '';
  return [`<${tag}>${escapeXml(heading)}${small}</${tag}>`, ...parts.map(partHtml)].join('\n');
}

/** The passport as an HTML file. */
export function passportHtml({ language, title, facts, sections }: Passport): string {
  return `<!doctype html>
<html lang="${escapeXml(language)}">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${POLICY}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeXml(title)}</title>
<style>${STYLE}</style>
</head>
<body>
<h1>${escapeXml(title)}</h1>
${factsHtml(facts)}
${sections.map(sectionHtml).join('\n')}
</body>
</html>
`;
}

/** `jeju-spring-passport` of `Jeju: Spring!`: letters and digits of any script, in one word. */
export function passportName(title: string): string {
  const slug = title
    .normalize('NFC')
    .toLowerCase()
    .match(/[\p{L}\p{N}][\p{L}\p{M}\p{N}]*/gu) ?? ['trip'];
  return `${slug.join('-')}-passport`;
}
