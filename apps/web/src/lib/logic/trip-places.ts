/**
 * The places a trip's notes name, read from their bodies as they are written: a
 * map link (Google Maps, Apple Maps), a link or a bare URL of one, decimal
 * coordinates (`35.6572, 139.7027`) and degrees, minutes and seconds, in the
 * order a reader reads the note, each with the time its line starts with and a
 * label. The server reads the same (`crates/model/src/trip_places.rs`); both
 * are held to `contracts/trip-place-vectors.json`. Read here from the note the
 * reader is editing, so that the map follows the words as they are typed.
 */
import { parseLocationText } from './trip-location.ts';
import { haversineKm } from './trip-polyline.ts';
import type {
  GeoPoint,
  NotePlace,
  TripComputeRouteResponse,
  TripDaySummary,
  TripLeg,
  TripNote,
  TripNotePlace,
  TripParsedLocation,
  TripTransitMode,
} from './trip-wire.ts';

/** The most characters a place's label keeps. */
export const PLACE_LABEL_MAX_CHARS = 120;
/** The most places one note gives. */
export const MAX_PLACES_PER_NOTE = 200;
/** The fewest decimals of each number of a pair of coordinates: fewer is a price. */
const MIN_DECIMALS = 3;
const LINE_TYPES = new Set(['paragraph', 'heading', 'codeBlock', 'detailsSummary']);

/** A node of a body as it is stored (ProseMirror JSON). */
interface BodyNode {
  readonly type?: string;
  readonly text?: string;
  readonly content?: readonly BodyNode[];
  readonly marks?: readonly { readonly type?: string; readonly attrs?: { href?: unknown } }[];
}

interface Segment {
  text: string;
  href: string | undefined;
}

interface Found {
  at: number;
  span: readonly [number, number];
  linkText: string | undefined;
  parsed: TripParsedLocation;
  url: string | undefined;
}

function collectLines(node: BodyNode, lines: (Segment[] | undefined)[]): void {
  const kind = node.type ?? '';
  if (kind === 'codeBlock') {
    lines.push(undefined);
    return;
  }
  if (LINE_TYPES.has(kind)) {
    const segments: Segment[] = [];
    for (const child of node.content ?? []) {
      if (child.type === 'text') {
        const link = child.marks?.find((mark) => mark.type === 'link')?.attrs?.href;
        segments.push({
          text: child.text ?? '',
          href: typeof link === 'string' ? link : undefined,
        });
      } else if (child.type === 'hardBreak') {
        segments.push({ text: ' ', href: undefined });
      }
    }
    lines.push(segments);
    return;
  }
  for (const child of node.content ?? []) collectLines(child, lines);
}

const isAsciiAlnum = (code: number): boolean =>
  (code >= 48 && code <= 57) || (code >= 65 && code <= 90) || (code >= 97 && code <= 122);
const isDigit = (char: string | undefined): boolean =>
  char !== undefined && char >= '0' && char <= '9';
const asciiLower = (text: string): string => text.replace(/[A-Z]/g, (c) => c.toLowerCase());
const isUrl = (text: string): boolean => /^https?:\/\//.test(asciiLower(text.slice(0, 8)));

/** A character a number standing alone is not next to. */
function isWordChar(char: string): boolean {
  return isAsciiAlnum(char.charCodeAt(0)) || './_@=!-+'.includes(char);
}

function urls(text: string): [number, number][] {
  const lower = asciiLower(text);
  const spans: [number, number][] = [];
  let from = 0;
  for (let start = lower.indexOf('http', from); start !== -1; start = lower.indexOf('http', from)) {
    const rest = lower.slice(start);
    if (!rest.startsWith('http://') && !rest.startsWith('https://')) {
      from = start + 4;
      continue;
    }
    const space = text.slice(start).search(/\s/);
    let end = space === -1 ? text.length : start + space;
    while (end > start && '.,;:!?)]}"\''.includes(text[end - 1] ?? '')) end -= 1;
    spans.push([start, end]);
    from = Math.max(end, start + 4);
  }
  return spans;
}

function decimalNumbers(text: string): [number, number][] {
  const numbers: [number, number][] = [];
  let index = 0;
  while (index < text.length) {
    const start = index;
    let cursor = index;
    if (text[cursor] === '-' || text[cursor] === '+') cursor += 1;
    const intStart = cursor;
    while (isDigit(text[cursor])) cursor += 1;
    const intDigits = cursor - intStart;
    if (intDigits === 0 || intDigits > 3 || text[cursor] !== '.') {
      index = cursor > start ? cursor : start + 1;
      continue;
    }
    cursor += 1;
    const fracStart = cursor;
    while (isDigit(text[cursor])) cursor += 1;
    const beforeOk = start === 0 || !isWordChar(text[start - 1] ?? '');
    const afterOk = cursor === text.length || !isWordChar(text[cursor] ?? '');
    if (cursor - fracStart >= MIN_DECIMALS && beforeOk && afterOk) numbers.push([start, cursor]);
    index = cursor;
  }
  return numbers;
}

/** Each of `items` but the first, with the one before it. */
function neighbours<T>(items: readonly T[]): [T, T][] {
  const pairs: [T, T][] = [];
  let previous: { item: T } | undefined;
  for (const item of items) {
    if (previous) pairs.push([previous.item, item]);
    previous = { item };
  }
  return pairs;
}

function decimalPairs(text: string): [number, number][] {
  const pairs: [number, number][] = [];
  for (const [a, b] of neighbours(decimalNumbers(text))) {
    if (text.slice(a[1], b[0]).trim() === ',') pairs.push([a[0], b[1]]);
  }
  return pairs;
}

function dmsPairs(text: string): [number, number][] {
  const parts: [number, number][] = [];
  for (let degree = text.indexOf('°'); degree !== -1; degree = text.indexOf('°', degree + 1)) {
    let start = degree;
    while (start > 0 && (isDigit(text[start - 1]) || text[start - 1] === '.')) start -= 1;
    if (start === degree) continue;
    for (let at = degree + 1; at < text.length; at += 1) {
      const char = text.charAt(at);
      if ('NSEW'.includes(char)) {
        parts.push([start, at + 1]);
        break;
      }
      if (!(isDigit(char) || /\s/.test(char) || `'".′″’”`.includes(char))) break;
    }
  }
  const pairs: [number, number][] = [];
  for (const [a, b] of neighbours(parts)) {
    if (
      text
        .slice(a[1], b[0])
        .trim()
        .replace(/^,+|,+$/g, '')
        .trim() === ''
    )
      pairs.push([a[0], b[1]]);
  }
  return pairs;
}

/** How many of `items`, in order, come before the first that `isAfter` holds for. */
function countBefore<T>(items: readonly T[], isAfter: (item: T) => boolean): number {
  let [low, high] = [0, items.length];
  while (low < high) {
    const middle = (low + high) >>> 1;
    if (isAfter(items[middle] as T)) high = middle;
    else low = middle + 1;
  }
  return low;
}

/**
 * Whether `start..end` overlaps one of `taken`, spans sorted by their starts that do not
 * overlap each other: only the last that starts before `end` can.
 */
function overlaps(taken: readonly (readonly [number, number])[], start: number, end: number) {
  const startingBefore = countBefore(taken, ([spanStart]) => spanStart >= end);
  return startingBefore > 0 && (taken[startingBefore - 1]?.[1] ?? 0) > start;
}

/**
 * The places among `candidates`, spans of coordinates in reading order: each that
 * overlaps none of `taken` (spans of the kinds before, sorted and apart) nor a place of
 * its own kind before it, read while fewer than `limit` of `before` (the places of the
 * kinds before, in reading order) and of its own stand before the next.
 */
function coordinates(
  text: string,
  candidates: readonly [number, number][],
  taken: readonly (readonly [number, number])[],
  before: readonly Found[],
  limit: number,
): Found[] {
  const found: Found[] = [];
  let ownEnd = 0;
  for (const [start, end] of candidates) {
    if (countBefore(before, (place) => place.at >= start) + found.length >= limit) break;
    if (start < ownEnd || overlaps(taken, start, end)) continue;
    const parsed = parseLocationText(text.slice(start, end));
    if (parsed && (parsed.source === 'decimal_coords' || parsed.source === 'dms_coords')) {
      ownEnd = end;
      found.push({ at: start, span: [start, end], linkText: undefined, parsed, url: undefined });
    }
  }
  return found;
}

const byPosition = (a: Found, b: Found): number => a.at - b.at;

/**
 * The first `limit` places, in reading order, of text that is no link, as the server
 * reads them (`crates/model/src/trip_places/scan.rs`): a span of text is one place, a
 * URL's before coordinates', DMS before decimal coordinates', and of two of one kind the
 * first's. Each kind is read only up to where `limit` places stand before it.
 */
function scanText(text: string, limit: number): Found[] {
  const found: Found[] = [];
  const taken: [number, number][] = [];
  for (const [start, end] of urls(text)) {
    if (found.length === limit) break;
    taken.push([start, end]);
    const url = text.slice(start, end);
    const parsed = parseLocationText(url);
    if (parsed) found.push({ at: start, span: [start, end], linkText: undefined, parsed, url });
  }
  const dms = coordinates(text, dmsPairs(text), taken, found, limit);
  taken.push(...dms.map((place) => [...place.span] as [number, number]));
  taken.sort((a, b) => a[0] - b[0]);
  found.push(...dms);
  found.sort(byPosition);
  const decimal = coordinates(text, decimalPairs(text), taken, found, limit);
  found.push(...decimal);
  return found.sort(byPosition).slice(0, limit);
}

/** The time a line starts with (`9:05`, then a space, a dash or nothing), as `HH:MM`, and its end. */
function leadingTime(line: string): [string | undefined, number] {
  const trimmed = line.trimStart();
  const skipped = line.length - trimmed.length;
  const match = /^(\d{1,2}):(\d{2})/.exec(trimmed);
  if (!match) return [undefined, 0];
  const end = match[0].length;
  const next = trimmed[end];
  if (next !== undefined && !(/\s/.test(next) || '-–—~·'.includes(next))) return [undefined, 0];
  const [hour, minute] = [Number(match[1]), Number(match[2])];
  if (hour > 23 || minute > 59) return [undefined, 0];
  return [`${String(hour).padStart(2, '0')}:${match[2]}`, skipped + end];
}

const SEPARATORS = '-–—~·:;.!?|,()[]→';

/** `text` without the blanks and separators around it, in one pass from either end. */
export function trimSeparators(text: string): string {
  const around = (char: string): boolean => char.trim() === '' || SEPARATORS.includes(char);
  let [from, to] = [0, text.length];
  while (from < to && around(text.charAt(from))) from += 1;
  while (to > from && around(text.charAt(to - 1))) to -= 1;
  return text.slice(from, to);
}

function restOfLine(line: string, timeEnd: number, found: readonly Found[]): string {
  const spans = [...found.map((one) => one.span), [0, timeEnd] as const].sort(
    (a, b) => a[0] - b[0] || a[1] - b[1],
  );
  let rest = '';
  let at = 0;
  for (const [start, end] of spans) {
    if (start > at) rest += `${line.slice(at, start)} `;
    at = Math.max(at, end);
  }
  rest += line.slice(Math.min(at, line.length));
  return trimSeparators(rest.split(/\s+/).filter(Boolean).join(' '));
}

const cut = (label: string): string => Array.from(label).slice(0, PLACE_LABEL_MAX_CHARS).join('');

/**
 * Merges consecutive segments sharing the same link `href` (or both unlinked) so inline
 * marks like bold/italic never split a single map link, URL, or coordinate pair.
 */
function coalesce(segments: readonly Segment[]): Segment[] {
  const merged: Segment[] = [];
  for (const segment of segments) {
    const last = merged[merged.length - 1];
    if (last && last.href === segment.href) {
      last.text += segment.text;
    } else {
      merged.push({ ...segment });
    }
  }
  return merged;
}

/**
 * The first `limit` places of one line, in the order they are written. The line is read
 * only as far as it takes to find them; their label is the words of the whole line but
 * its time and those places.
 */
function placesOfLine(
  segments: readonly Segment[],
  limit: number,
): Omit<NotePlace, 'ordinal' | 'line'>[] {
  let plain = '';
  const found: Found[] = [];
  for (const segment of coalesce(segments)) {
    const at = plain.length;
    const left = limit - found.length;
    if (left <= 0) {
      plain += segment.text;
      continue;
    }
    const parsedLink = segment.href ? parseLocationText(segment.href) : undefined;
    if (segment.href && parsedLink) {
      const shown = segment.text.trim();
      const linkText = shown && !isUrl(shown) && !parseLocationText(shown) ? shown : undefined;
      const span = [at, at + segment.text.length] as const;
      found.push({ at, span, linkText, parsed: parsedLink, url: segment.href });
      plain += segment.text;
      continue;
    }
    plain += segment.text;
    for (const one of scanText(segment.text, left)) {
      found.push({ ...one, at: one.at + at, span: [one.span[0] + at, one.span[1] + at] });
    }
  }
  found.sort((a, b) => a.at - b.at);
  const [time, timeEnd] = leadingTime(plain);
  const rest = restOfLine(plain, timeEnd, found);
  return found.map((one) => ({
    label: cut(one.linkText ?? (rest || one.parsed.label || '')),
    ...(time ? { time } : {}),
    lat: one.parsed.lat,
    lng: one.parsed.lng,
    source: one.parsed.source,
    ...(one.url ? { url: one.url } : {}),
  }));
}

/** The places a note's body names, in reading order. */
export function notePlaces(body: unknown): NotePlace[] {
  if (!body || typeof body !== 'object') return [];
  const lines: (Segment[] | undefined)[] = [];
  collectLines(body, lines);
  const places: NotePlace[] = [];
  for (const [line, segments] of lines.entries()) {
    if (!segments) continue;
    const left = MAX_PLACES_PER_NOTE - places.length;
    if (left === 0) break;
    for (const place of placesOfLine(segments, left)) {
      places.push({ ordinal: places.length + 1, line, ...place });
    }
  }
  return places;
}

const round1 = (value: number): number => Math.round(value * 10) / 10;

/** The offline estimate of a leg: the straight line, a detour factor and a speed by mode. */
export function estimateRoute(
  origin: GeoPoint,
  destination: GeoPoint,
  mode: TripTransitMode,
): TripComputeRouteResponse {
  if (mode === 'none') {
    return { source: 'haversine_estimate', transitMinutes: 0, distanceKm: 0, routePolyline: null };
  }
  const straight = haversineKm(origin, destination);
  const legs: Record<Exclude<TripTransitMode, 'none'>, readonly [number, number, number]> = {
    drive: [1.28, straight > 80 ? 85 : 60, 0],
    walk: [1.2, 4.8, 0],
    transit: [1.25, 32, 8],
    flight: [1, 750, 45],
    ferry: [1.15, 30, 15],
  };
  const [factor, speed, buffer] = legs[mode];
  const distanceKm = round1(straight * factor);
  const minutes = distanceKm <= 0 ? 0 : (distanceKm / speed) * 60 + buffer;
  return {
    source: 'haversine_estimate',
    transitMinutes: Math.max(0, Math.min(1_000_000, Math.round(minutes))),
    distanceKm,
    routePolyline: null,
  };
}

/** How the estimate takes a leg: on foot under 1.5 km, by air over 700 km, by road between. */
const legMode = (km: number): TripTransitMode =>
  km < 1.5 ? 'walk' : km > 700 ? 'flight' : 'drive';

/** A day's places as its route: the legs between consecutive places and their sums. */
export function daySummary(note: TripNote, places: readonly NotePlace[]): TripDaySummary {
  const legs: TripLeg[] = [];
  for (const [from, to] of neighbours(places)) {
    const mode = legMode(haversineKm(from, to));
    const estimate = estimateRoute(from, to, mode);
    legs.push({
      fromOrdinal: from.ordinal,
      toOrdinal: to.ordinal,
      mode,
      distanceKm: estimate.distanceKm,
      minutes: estimate.transitMinutes,
    });
  }
  return {
    noteId: note.id,
    ...(note.dayDate ? { dayDate: note.dayDate } : {}),
    placeCount: places.length,
    legs,
    distanceKm: round1(legs.reduce((sum, leg) => sum + leg.distanceKm, 0)),
    minutes: legs.reduce((sum, leg) => sum + leg.minutes, 0),
  };
}

/** The places of `notes`, in their order, and a summary of each day's note. */
export function tripPlaces(notes: readonly TripNote[]): {
  places: TripNotePlace[];
  days: TripDaySummary[];
} {
  const places: TripNotePlace[] = [];
  const days: TripDaySummary[] = [];
  for (const note of notes) {
    const found = notePlaces(note.body);
    if (note.sectionKind === 'day') days.push(daySummary(note, found));
    for (const place of found) {
      places.push({
        noteId: note.id,
        sectionKind: note.sectionKind,
        ...(note.dayDate ? { dayDate: note.dayDate } : {}),
        ...place,
      });
    }
  }
  return { places, days };
}
