/**
 * Reader-facing words for trip place search, map-link parsing, and route
 * computation (`searchTripPlaces`, `parseTripLocation`, `computeTripRoute`),
 * plus Markdown formatting for inserting a chosen place into a trip note.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/problems.ts';

/** Turns a trip geo refusal into plain words for the reader, without server internals. */
export function tripGeoProblem(error: unknown, fallback: () => string): string {
  if (!isBackendError(error)) return fallback();
  switch (error.reason) {
    case 'external_geo_disabled':
      return m.trip_geo_err_disabled();
    case 'geo_not_configured':
    case 'geo_key_unreadable':
      return m.trip_geo_err_not_configured();
    case 'geo_rate_limited':
      return m.trip_geo_err_rate_limited();
    case 'geo_unavailable':
      return m.trip_geo_err_unavailable();
    default:
      break;
  }
  if (error.status === 429) return m.trip_geo_err_rate_limited();
  if (error.status === 503) return m.trip_geo_err_unavailable();
  return fallback();
}

/** Formats a place as a Markdown Google Maps link that `notePlaces` extracts onto the map. */
export function placeMarkdown(label: string, lat: number, lng: number): string {
  const cleaned = label
    .replace(/[[\]\\]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
  const safeLabel = cleaned || `${lat.toFixed(4)}, ${lng.toFixed(4)}`;
  const coords = `${Number(lat.toFixed(6))},${Number(lng.toFixed(6))}`;
  return `[${safeLabel}](https://www.google.com/maps/search/?api=1&query=${coords})`;
}
