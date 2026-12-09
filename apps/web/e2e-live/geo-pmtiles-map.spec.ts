/**
 * Offline self-hosted vector maps (PMTiles + lazy MapLibre GL) against the real server:
 *
 * - Verifies `TripRouteMap` vector map mode renders the `< 50 KB` synthetic `.pmtiles`
 *   fixture with the numbered places a day's note names, the overview's lodging and the
 *   Plan B's place, 2D/3D pitch toggle, SVG fallback toggle, and Protomaps +
 *   OpenStreetMap attribution.
 * - Verifies Board Map view (`ViewType === 'map'`) and Board card location/route map
 *   render lazily ONLY when opened (zero `maplibre-gl` or `/api/geo/` fetches on Kanban).
 * - Strictly enforces zero external network calls (`connect-src 'self'`), zero CORS
 *   preflight (`OPTIONS`) requests, zero `securitypolicyviolation` events under
 *   `worker-src 'self' blob:`, and `206 Partial Content` Range serving on `/api/geo/planet.pmtiles`.
 */
import { expect, test, type Page } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US' });

interface NetworkAudit {
  externalRequests: string[];
  preflights: string[];
  pmtilesStatuses: number[];
  mapChunkRequests: string[];
  cspViolations: () => Promise<string[]>;
}

/**
 * A trip of one day (2026-07-01) whose notes name Seoul and Busan stations on
 * the day, a lodging in the overview, and Namsan Tower in the Plan B: written
 * as the notes' bodies, from which the server reads the places.
 */
async function tripWithPlaces(
  api: Awaited<ReturnType<typeof signedIn>>,
  workspaceId: string,
  title: string,
): Promise<Schemas['Container']> {
  const trip = (await (
    await api.post(`/api/v1/w/${workspaceId}/trips`, {
      data: { title, visibility: 'private', startDate: '2026-07-01', endDate: '2026-07-01' },
    })
  ).json()) as Schemas['Container'];
  const snapshot = (await (
    await api.get(`/api/v1/w/${workspaceId}/trips/${trip.id}`)
  ).json()) as Schemas['TripSnapshot'];
  const line = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });
  const bodies: Record<string, string[]> = {
    overview: ['Haeundae Stay 35.1587, 129.1604'],
    day: ['09:00 Seoul Station 37.5547, 126.9707', '12:30 Busan Station 35.1152, 129.0422'],
    plan_b: ['Namsan Tower 37.5512, 126.9882'],
  };
  for (const note of snapshot.notes) {
    const written = await api.patch(`/api/v1/w/${workspaceId}/trips/${trip.id}/notes/${note.id}`, {
      data: {
        readAt: note.updatedAt,
        body: { type: 'doc', content: (bodies[note.sectionKind] ?? []).map(line) },
      },
    });
    expect(written.ok()).toBe(true);
  }
  return trip;
}

async function attachNetworkAudit(page: Page, baseURL: string): Promise<NetworkAudit> {
  const expectedOrigin = new URL(baseURL).origin;
  const externalRequests: string[] = [];
  const preflights: string[] = [];
  const pmtilesStatuses: number[] = [];
  const mapChunkRequests: string[] = [];

  await page.addInitScript(() => {
    const violations: string[] = [];
    (window as unknown as { __cspViolations: string[] }).__cspViolations = violations;
    document.addEventListener('securitypolicyviolation', (event) => {
      violations.push(`${event.violatedDirective}:${event.blockedURI}`);
    });
  });

  page.on('request', (req) => {
    const url = req.url();
    if (req.method() === 'OPTIONS') preflights.push(url);
    if (url.startsWith('http://') || url.startsWith('https://')) {
      if (new URL(url).origin !== expectedOrigin) externalRequests.push(url);
    }
    if (url.includes('maplibre-gl') || url.includes('/api/geo/')) {
      mapChunkRequests.push(url);
    }
  });

  page.on('response', (res) => {
    const url = res.url();
    if (url.includes('/api/geo/planet.pmtiles')) {
      pmtilesStatuses.push(res.status());
    }
  });

  return {
    externalRequests,
    preflights,
    pmtilesStatuses,
    mapChunkRequests,
    cspViolations: () =>
      page.evaluate(
        () => (window as unknown as { __cspViolations?: string[] }).__cspViolations ?? [],
      ),
  };
}

test('TripRouteMap renders offline PMTiles vector map with zero external requests or CSP violations', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const traveler = person('trip-map');
  await register(base, traveler);
  const api = await signedIn(base, traveler);
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const workspaceId = workspaces[0]?.id ?? '';

  const trip = await tripWithPlaces(api, workspaceId, 'Korea Self-Hosted Vector Trip');
  await api.dispose();

  const errors = watchErrors(page);
  const audit = await attachNetworkAudit(page, base);

  await page.goto(`/w/${workspaceId}/trips/${trip.id}`);
  await signInOnPage(page, traveler);
  await expect(page.getByTestId('trip-screen')).toBeVisible();

  const vectorMap = page.getByTestId('vector-map');
  await expect(vectorMap).toBeVisible({ timeout: 15_000 });
  await expect(vectorMap).toHaveAttribute('data-ready', 'true', { timeout: 15_000 });
  await expect(page.getByTestId('vector-map-canvas').locator('canvas')).toBeVisible();

  // Attribution control shows Protomaps + OpenStreetMap contributors.
  const attribution = page.getByTestId('vector-map-attribution');
  await expect(attribution).toContainText('Protomaps');
  await expect(attribution).toContainText('OpenStreetMap contributors');

  // The day's numbered places, the overview's lodging and the Plan B's place.
  await expect(page.getByTestId('trip-map-pin')).toHaveCount(2);
  await expect(page.getByTestId('trip-map-lodging')).toHaveCount(1);
  await expect(page.getByTestId('trip-map-planb')).toHaveCount(1);

  // Toggle 2D -> 3D -> 2D pitch.
  await expect(vectorMap).toHaveAttribute('data-pitch', '2d');
  await page.getByTestId('vector-map-pitch').click();
  await expect(vectorMap).toHaveAttribute('data-pitch', '3d');
  await page.getByTestId('vector-map-pitch').click();
  await expect(vectorMap).toHaveAttribute('data-pitch', '2d');

  // Toggle cleanly to Offline SVG and back to Vector map.
  await page.getByTestId('trip-map-vector-toggle').click();
  await expect(page.getByTestId('vector-map')).toHaveCount(0);
  await page.getByTestId('trip-map-vector-toggle').click();
  await expect(page.getByTestId('vector-map')).toHaveAttribute('data-ready', 'true', {
    timeout: 15_000,
  });

  // Strict offline & PIPA assertions.
  expect(audit.pmtilesStatuses).toContain(206);
  expect(audit.externalRequests).toEqual([]);
  expect(audit.preflights).toEqual([]);
  expect(await audit.cspViolations()).toEqual([]);
  expect(errors).toEqual([]);
});

test('Board Map view and card location/route map load lazily with zero leaks on Kanban', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('board-map');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: 'Field Sites',
    cards: [
      { title: 'Seoul City Hall', status: 'To do', note: '37.5665, 126.9780' },
      {
        title: 'Korea Express Route',
        status: 'Doing',
        note: '37.5665, 126.9780\n36.3504, 127.3845\n35.1796, 129.0756',
      },
      { title: 'Plain Checklist', status: 'Done', note: 'No coordinates here' },
    ],
  });
  await api.dispose();

  const errors = watchErrors(page);
  const audit = await attachNetworkAudit(page, base);

  // Open Kanban view first: maplibre-gl and /api/geo/ MUST NOT be fetched.
  await page.goto(boardPath(board, board.viewId));
  await signInOnPage(page, owner);
  await expect(page.getByTestId('board-page')).toBeVisible();
  await expect(page.getByText('Seoul City Hall')).toBeVisible();
  expect(audit.mapChunkRequests).toEqual([]);

  // Open the route card directly from Kanban -> card-location-bar appears, map still NOT loaded.
  await page.getByText('Korea Express Route').click();
  await expect(page.getByTestId('card-location-bar')).toBeVisible();
  expect(audit.mapChunkRequests).toEqual([]);

  // Click "Show on map" -> lazy CardLocationMap + MapLibre load on demand with 3 pins.
  await page.getByTestId('card-location-map-toggle').click();
  const cardVectorMap = page.getByTestId('card-location-map').getByTestId('vector-map');
  await expect(cardVectorMap).toHaveAttribute('data-ready', 'true', { timeout: 15_000 });
  await expect(page.getByTestId('card-map-pin')).toHaveCount(3);
  await page.keyboard.press('Escape');

  // Add a Map board view via the view switcher and assert all 4 pins & 1 route render.
  await page.getByRole('navigation', { name: 'Views' }).locator('[data-tool="views"]').click();
  await page.getByRole('menuitem', { name: 'Add map view' }).click();
  const boardMap = page.getByTestId('board-map-view');
  await expect(boardMap).toBeVisible();
  await expect(boardMap.getByTestId('vector-map')).toHaveAttribute('data-ready', 'true', {
    timeout: 15_000,
  });
  await expect(boardMap.getByTestId('board-map-pin')).toHaveCount(4);
  await expect(boardMap.getByTestId('board-map-summary')).toContainText('4 locations');
  await expect(boardMap.getByTestId('board-map-summary')).toContainText('1 routes');
  await expect(boardMap.getByTestId('vector-map-attribution')).toContainText(
    'OpenStreetMap contributors',
  );

  // Strict offline & PIPA assertions.
  expect(audit.pmtilesStatuses).toContain(206);
  expect(audit.externalRequests).toEqual([]);
  expect(audit.preflights).toEqual([]);
  expect(await audit.cspViolations()).toEqual([]);
  expect(errors).toEqual([]);
});

test('TripRouteMap falls back to offline SVG when planet.pmtiles responds with 500, 429, or 200 HTML', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const traveler = person('trip-map-fallback');
  await register(base, traveler);
  const api = await signedIn(base, traveler);
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const workspaceId = workspaces[0]?.id ?? '';

  const trip = await tripWithPlaces(api, workspaceId, 'Basemap Fallback Trip');
  await api.dispose();

  const errors = watchErrors(page);
  const tripUrl = `/w/${workspaceId}/trips/${trip.id}`;

  // Sign in once on the trip page, then exercise each basemap failure mode via route interception.
  await page.goto(tripUrl);
  await signInOnPage(page, traveler);
  await expect(page.getByTestId('trip-screen')).toBeVisible();

  const failureModes = [
    {
      label: '500',
      status: 500,
      contentType: 'application/problem+json',
      body: '{"title":"Internal server error","status":500}',
    },
    {
      label: '429',
      status: 429,
      contentType: 'application/problem+json',
      body: '{"title":"Too many requests","status":429}',
    },
    {
      label: '200 HTML',
      status: 200,
      contentType: 'text/html; charset=utf-8',
      body: '<!doctype html><html><body>SPA fallback</body></html>',
    },
  ] as const;

  for (const mode of failureModes) {
    let intercepted = 0;
    const handler = async (route: Parameters<Parameters<Page['route']>[1]>[0]) => {
      intercepted += 1;
      await route.fulfill({
        status: mode.status,
        contentType: mode.contentType,
        body: mode.body,
      });
    };
    await page.route('**/api/geo/planet.pmtiles*', handler);
    try {
      await page.goto(tripUrl);
      await expect(page.getByTestId('trip-screen')).toBeVisible();
      await expect
        .poll(() => intercepted, {
          message: `expected planet.pmtiles interception for ${mode.label}`,
          timeout: 15_000,
        })
        .toBeGreaterThan(0);
      await expect(page.getByTestId('vector-map')).toHaveCount(0, { timeout: 15_000 });
      await expect(page.getByTestId('trip-map').locator('svg.map-svg')).toBeVisible({
        timeout: 15_000,
      });
      await expect(page.getByTestId('trip-map-fit')).toBeVisible();
      await expect(page.getByTestId('trip-map-pin')).toHaveCount(2);
    } finally {
      await page.unroute('**/api/geo/planet.pmtiles*', handler);
    }
  }

  expect(errors).toEqual([]);
});
