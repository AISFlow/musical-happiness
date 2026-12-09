/**
 * A trip's offline files in memory, shaped as the server writes them
 * (`trip_exports.rs`): the places the notes name as GPX waypoints or GeoJSON
 * points, and every timed place of a day as a floating-time calendar event.
 */
import type { TripExportFormat, TripSnapshot } from '../trip-types.ts';

const xml = (text: string): string =>
  text.replace(/[<>&"']/g, (c) => `&#${String(c.codePointAt(0))};`);
const ics = (text: string): string =>
  text
    .replace(/[\\;,]/g, (c) => `\\${c}`)
    .replace(/\r\n?|\n/g, '\\n')
    // eslint-disable-next-line no-control-regex -- control characters are what is dropped
    .replace(/[\u0000-\u001f\u007f]/g, '');
const stamp = (date: string, clock?: string | null): string =>
  `${date.replaceAll('-', '')}T${(clock ?? '00:00').replace(':', '')}00`;

export function exportText(trip: TripSnapshot, format: Exclude<TripExportFormat, 'xlsx'>): string {
  const placed = trip.extractedPlaces;
  if (format === 'geojson') {
    return JSON.stringify({
      type: 'FeatureCollection',
      features: placed.map((place) => ({
        type: 'Feature',
        geometry: { type: 'Point', coordinates: [place.lng, place.lat] },
        properties: {
          title: place.label,
          dayDate: place.dayDate ?? null,
          time: place.time ?? null,
          noteId: place.noteId,
        },
      })),
    });
  }
  if (format === 'gpx') {
    const points = placed
      .map(
        (place) =>
          `<wpt lat="${String(place.lat)}" lon="${String(place.lng)}"><name>${xml(place.label)}</name></wpt>`,
      )
      .join('');
    return `<?xml version="1.0" encoding="UTF-8"?><gpx version="1.1" creator="fvoci" xmlns="http://www.topografix.com/GPX/1/1">${points}</gpx>`;
  }
  // RFC 5545: every event has its stamp (UTC); a place has a time to start, and no end.
  const now = `${new Date().toISOString().replace(/[-:]/g, '').slice(0, 15)}Z`;
  const events = placed
    .filter((place) => place.dayDate && place.time)
    .map((place, at) =>
      [
        'BEGIN:VEVENT',
        `UID:${place.noteId}-${String(at)}@fvoci`,
        `DTSTAMP:${now}`,
        `DTSTART:${stamp(place.dayDate ?? '', place.time)}`,
        `SUMMARY:${ics(place.label)}`,
        'END:VEVENT',
      ].join('\r\n'),
    );
  return ['BEGIN:VCALENDAR', 'VERSION:2.0', 'PRODID:-//fvoci//trip//EN', ...events, 'END:VCALENDAR']
    .join('\r\n')
    .concat('\r\n');
}
