/**
 * Offline extraction of geographic coordinates and multi-stop routes from board cards.
 *
 * Scans each card's `text` and `url` properties using `parseLocationText` (decimal pairs,
 * DMS coordinates, and common map links) with zero network requests. Cards with one
 * coordinate become pins; cards with two or more coordinates also yield an ordered route.
 */
import { parseLocationText } from './trip-location.ts';
import { cardProperties, type Card, type PropertyTemplate } from './wire.ts';

export interface BoardCardPoint {
  id: string;
  cardId: string;
  cardTitle: string;
  label: string;
  propertyName: string;
  lat: number;
  lng: number;
  /** 1-based waypoint index within the card. */
  order: number;
}

export interface BoardCardRoute {
  id: string;
  cardId: string;
  cardTitle: string;
  points: readonly BoardCardPoint[];
}

export interface BoardLocations {
  points: readonly BoardCardPoint[];
  routes: readonly BoardCardRoute[];
}

const LOCATION_PROPERTY_TYPES = new Set(['text', 'url']);

/** Splits a single line on `;` outside `http://` and `https://` URLs. */
function splitNonUrlSemicolons(line: string): string[] {
  const parts: string[] = [];
  let start = 0;
  let inUrl = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? '';
    if (inUrl) {
      if (/\s/.test(ch)) inUrl = false;
      continue;
    }
    if ((ch === 'h' || ch === 'H') && /^https?:\/\//i.test(line.slice(i, i + 8))) {
      inUrl = true;
      continue;
    }
    if (ch === ';') {
      const part = line.slice(start, i).trim();
      if (part) parts.push(part);
      start = i + 1;
    }
  }
  const tail = line.slice(start).trim();
  if (tail) parts.push(tail);
  return parts;
}

/** Splits a multi-line or semicolon-delimited property value into candidate location strings. */
function candidateLines(raw: string): string[] {
  const trimmed = raw.trim();
  if (!trimmed) return [];
  const lines = trimmed
    .split(/\r?\n/)
    .flatMap((line) => splitNonUrlSemicolons(line.trim()))
    .filter(Boolean);
  return lines.length > 0 ? lines : [trimmed];
}

/**
 * Extracts ordered geographic points from a single card's `text` and `url` properties.
 * Deduplicates consecutive identical coordinates so repeated values do not clutter a route.
 */
export function extractCardLocations(
  card: Card,
  templates: readonly PropertyTemplate[],
): BoardCardPoint[] {
  const properties = cardProperties(card);
  const points: BoardCardPoint[] = [];

  for (const template of templates) {
    if (!LOCATION_PROPERTY_TYPES.has(template.type)) continue;
    const value = properties[template.id];
    if (typeof value !== 'string' || !value.trim()) continue;

    for (const candidate of candidateLines(value)) {
      const parsed = parseLocationText(candidate);
      if (!parsed) continue;
      const previous = points.at(-1);
      if (
        previous &&
        Math.abs(previous.lat - parsed.lat) < 1e-6 &&
        Math.abs(previous.lng - parsed.lng) < 1e-6
      ) {
        continue;
      }
      const order = points.length + 1;
      points.push({
        id: `${card.id}:${String(order)}`,
        cardId: card.id,
        cardTitle: card.title,
        label: parsed.label || card.title || template.name,
        propertyName: template.name,
        lat: parsed.lat,
        lng: parsed.lng,
        order,
      });
    }
  }
  return points;
}

/**
 * Extracts every mappable point and multi-point route across a board view's cards.
 */
export function extractBoardLocations(
  cards: readonly Card[],
  templates: readonly PropertyTemplate[],
): BoardLocations {
  const points: BoardCardPoint[] = [];
  const routes: BoardCardRoute[] = [];

  for (const card of cards) {
    const cardPoints = extractCardLocations(card, templates);
    if (cardPoints.length === 0) continue;
    points.push(...cardPoints);
    if (cardPoints.length >= 2) {
      routes.push({
        id: `route:${card.id}`,
        cardId: card.id,
        cardTitle: card.title,
        points: cardPoints,
      });
    }
  }

  return { points, routes };
}
