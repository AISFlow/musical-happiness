import { describe, expect, it } from 'vitest';

import { extractBoardLocations, extractCardLocations } from '$lib/logic/board-locations.ts';
import { createBlock, createCard, type Card, type PropertyTemplate } from '$lib/logic/wire.ts';

const templates: PropertyTemplate[] = [
  { id: 'loc', name: 'Location', type: 'text', options: [] },
  { id: 'link', name: 'Map URL', type: 'url', options: [] },
  { id: 'status', name: 'Status', type: 'select', options: [] },
];

function cardWith(id: string, title: string, properties: Record<string, string>): Card {
  return createCard({
    ...createBlock(),
    id,
    containerId: 'b1',
    parentId: 'b1',
    type: 'card',
    title,
    fields: { properties },
  });
}

describe('offline board card location & route extraction', () => {
  it('extracts a single pin from a card with decimal coordinates or a map URL', () => {
    const card = cardWith('c1', 'Gyeongbokgung Palace', {
      loc: '37.5796, 126.9770',
      status: 'open',
    });

    const points = extractCardLocations(card, templates);
    expect(points).toHaveLength(1);
    expect(points[0]).toMatchObject({
      cardId: 'c1',
      cardTitle: 'Gyeongbokgung Palace',
      order: 1,
    });
    expect(points[0]?.lat).toBeCloseTo(37.5796, 4);
    expect(points[0]?.lng).toBeCloseTo(126.977, 4);
  });

  it('extracts multi-stop routes from multi-line or multi-property cards and deduplicates repeats', () => {
    const routeCard = cardWith('c2', 'Seoul to Busan Drive', {
      loc: '37.5665, 126.9780\n36.3504, 127.3845',
      link: 'https://www.google.com/maps/@35.1796,129.0756,14z',
    });
    const dupCard = cardWith('c3', 'Duplicate Coords', {
      loc: '37.5665, 126.9780; 37.5665, 126.9780',
    });
    const plainCard = cardWith('c4', 'No Coordinates', {
      loc: 'Just a text note without coordinates',
    });

    const result = extractBoardLocations([routeCard, dupCard, plainCard], templates);
    expect(result.points).toHaveLength(4);
    expect(result.routes).toHaveLength(1);
    expect(result.routes[0]?.cardId).toBe('c2');
    expect(result.routes[0]?.points.map((p) => p.order)).toEqual([1, 2, 3]);
  });

  it('preserves semicolons inside http(s) map URLs while still splitting plain text on semicolons', () => {
    const card = cardWith('c5', 'Matrix URL & Plain Coords', {
      link: 'https://www.google.com/maps/place/Cafe;Bar/@37.5665,126.9780,15z',
      loc: '36.3504, 127.3845; 35.1796, 129.0756\nhttp://maps.apple.com/?q=Stop;One&ll=33.4996,126.5312',
    });

    const points = extractCardLocations(card, templates);
    expect(points).toHaveLength(4);
    expect(points[0]?.lat).toBeCloseTo(36.3504, 4);
    expect(points[1]?.lat).toBeCloseTo(35.1796, 4);
    expect(points[2]).toMatchObject({ label: 'Stop;One' });
    expect(points[2]?.lat).toBeCloseTo(33.4996, 4);
    expect(points[3]).toMatchObject({ label: 'Cafe;Bar' });
    expect(points[3]?.lat).toBeCloseTo(37.5665, 4);
  });
});
