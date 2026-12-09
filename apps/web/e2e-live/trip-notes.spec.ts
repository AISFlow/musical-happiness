/**
 * A trip's notes against the real server: made with a note a day of its
 * dates, the places a note names read by the server from its body, and what
 * is typed in a note's room put on the map at once and written to the note a
 * little after, on a phone (one pane at a time), a laptop (two), and large
 * monitors (three); and the trip as a workbook of two sheets (and its sheet
 * of help), saved from the page, written back over the trip unchanged, and
 * read into a new trip that is the same. Every name, place and amount is made
 * up or public.
 */
import { readFileSync } from 'node:fs';
import { inflateRawSync } from 'node:zlib';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { person, register, signedIn, signInOnPage, watchErrors, type Schemas } from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'Asia/Seoul' });

const DAYS = ['2026-07-01', '2026-07-02', '2026-07-03'] as const;

/** A trip of three days in the reader's first workspace, its first day naming two places. */
async function seededTrip(api: APIRequestContext, title: string) {
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const workspaceId = workspaces[0]?.id ?? '';
  const made = await api.post(`/api/v1/w/${workspaceId}/trips`, {
    data: { title, visibility: 'private', startDate: DAYS[0], endDate: DAYS[2] },
  });
  expect(made.ok()).toBe(true);
  const trip = (await made.json()) as Schemas['Container'];
  const read = await snapshot(api, workspaceId, trip.id);
  expect(read.notes.map((note) => [note.sectionKind, note.dayDate ?? null])).toEqual([
    ['overview', null],
    ['day', DAYS[0]],
    ['day', DAYS[1]],
    ['day', DAYS[2]],
    ['plan_b', null],
  ]);
  const first = read.notes[1];
  if (!first) throw new Error('no first day');
  const line = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });
  const written = await api.patch(`/api/v1/w/${workspaceId}/trips/${trip.id}/notes/${first.id}`, {
    data: {
      readAt: first.updatedAt,
      body: {
        type: 'doc',
        content: [
          line('09:00 Gyeongbokgung 37.5796, 126.9770'),
          line('12:00 Gwangjang Market 37.5700, 126.9996'),
        ],
      },
    },
  });
  expect(written.ok()).toBe(true);
  const traveler = (await (
    await api.post(`/api/v1/w/${workspaceId}/trips/${trip.id}/travelers`, {
      data: { name: 'Ari' },
    })
  ).json()) as Schemas['TripTraveler'];
  const spent = await api.post(`/api/v1/w/${workspaceId}/trips/${trip.id}/expenses`, {
    data: {
      title: 'Lunch',
      amountMinor: 24_000,
      currency: 'KRW',
      expenseDate: DAYS[0],
      paidByTravelerId: traveler.id,
      category: 'food',
    },
  });
  expect(spent.ok()).toBe(true);
  return { workspaceId, tripId: trip.id, firstNote: first.id };
}

async function snapshot(
  api: APIRequestContext,
  workspaceId: string,
  tripId: string,
): Promise<Schemas['TripSnapshot']> {
  const read = await api.get(`/api/v1/w/${workspaceId}/trips/${tripId}`);
  expect(read.ok()).toBe(true);
  return (await read.json()) as Schemas['TripSnapshot'];
}

/** What of a trip a workbook carries: its notes' titles and days, their places, the money. */
function shapeOf(read: Schemas['TripSnapshot']) {
  return {
    notes: read.notes.map((note) => [note.sectionKind, note.dayDate ?? null, note.title]),
    places: read.extractedPlaces.map((place) => [place.label, place.time ?? null]),
    travelers: read.travelers.map((one) => one.name),
    expenses: read.expenses.map((one) => [one.title, one.amountMinor, one.currency]),
  };
}

/** The names of the sheets of an `.xlsx` workbook, read from its `xl/workbook.xml`. */
function sheetNames(workbook: Buffer): string[] {
  const end = workbook.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
  const count = workbook.readUInt16LE(end + 10);
  let at = workbook.readUInt32LE(end + 16);
  for (let entry = 0; entry < count; entry += 1) {
    const method = workbook.readUInt16LE(at + 10);
    const size = workbook.readUInt32LE(at + 20);
    const nameLength = workbook.readUInt16LE(at + 28);
    const skip = nameLength + workbook.readUInt16LE(at + 30) + workbook.readUInt16LE(at + 32);
    const local = workbook.readUInt32LE(at + 42);
    const name = workbook.toString('utf8', at + 46, at + 46 + nameLength);
    at += 46 + skip;
    if (name !== 'xl/workbook.xml') continue;
    const start =
      local + 30 + workbook.readUInt16LE(local + 26) + workbook.readUInt16LE(local + 28);
    const packed = workbook.subarray(start, start + size);
    const xml = (method === 8 ? inflateRawSync(packed) : packed).toString('utf8');
    return [...xml.matchAll(/<sheet [^>]*name="([^"]+)"/g)].map((match) => match[1] ?? '');
  }
  return [];
}

/** The editor of the open note, once its room has given it the document. */
async function noteEditor(page: Page) {
  const body = page.getByTestId('trip-note-body');
  await expect(body).toHaveAttribute('data-editor', 'ready', { timeout: 20_000 });
  return body.locator('[contenteditable="true"]').first();
}

test('a note’s places are on the map as typed, and on the trip once written, at every width', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const traveler = person('trip-notes');
  await register(base, traveler);
  const api = await signedIn(base, traveler);
  const trip = await seededTrip(api, 'Seoul Notes Trip');
  const errors = watchErrors(page);
  const address = `/w/${trip.workspaceId}/trips/${trip.tripId}?note=${trip.firstNote}`;
  await page.goto(address);
  await signInOnPage(page, traveler);
  await expect(page.getByTestId('trip-screen')).toBeVisible();

  const widths = [
    { width: 390, height: 844, panes: 1 },
    { width: 1280, height: 800, panes: 2 },
    { width: 1920, height: 1080, panes: 3 },
    { width: 2560, height: 1440, panes: 3 },
  ] as const;
  let pins = 2;
  for (const [index, size] of widths.entries()) {
    await page.setViewportSize({ width: size.width, height: size.height });
    await page.goto(address);
    await expect(page.getByTestId('trip-note')).toHaveAttribute('data-note', trip.firstNote);
    const columns = await page.evaluate(() => {
      const left = (id: string) => {
        const box = document.querySelector(`[data-testid="${id}"]`)?.getBoundingClientRect();
        return box && box.width > 0 && box.height > 0 ? [Math.round(box.left)] : [];
      };
      return new Set([...left('trip-notes-nav'), ...left('trip-note'), ...left('trip-map-pane')])
        .size;
    });
    expect(columns, `${String(size.width)} px`).toBe(size.panes);
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
    ).toBeLessThanOrEqual(0);

    // Typed in the note's room: on the map at once.
    const label = `Spot ${String(size.width)}`;
    const editor = await noteEditor(page);
    await editor.click();
    await page.keyboard.press('ControlOrMeta+End');
    await page.keyboard.press('Enter');
    await page.keyboard.type(`${label} 37.5${String(index)}00, 127.0${String(index)}00`);
    pins += 1;
    if (size.panes === 1) await page.getByTestId('trip-tab-map').click();
    await expect(page.getByTestId('trip-map-pin')).toHaveCount(pins, { timeout: 15_000 });
    // Written to the note a little after: the server reads the place from it.
    await expect
      .poll(
        async () =>
          (await snapshot(api, trip.workspaceId, trip.tripId)).extractedPlaces.map(
            (place) => place.label,
          ),
        { timeout: 30_000 },
      )
      .toContain(label);
  }
  await api.dispose();
  expect(errors).toEqual([]);
});

test('a trip saved as a workbook of two sheets is written back the same, and read into a new trip', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const traveler = person('trip-xlsx');
  await register(base, traveler);
  const api = await signedIn(base, traveler);
  const trip = await seededTrip(api, 'Seoul Workbook Trip');
  const before = shapeOf(await snapshot(api, trip.workspaceId, trip.tripId));
  expect(before.places).toEqual([
    ['Gyeongbokgung', '09:00'],
    ['Gwangjang Market', '12:00'],
  ]);
  const errors = watchErrors(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`/w/${trip.workspaceId}/trips/${trip.tripId}`);
  await signInOnPage(page, traveler);
  await expect(page.getByTestId('trip-screen')).toBeVisible();

  // Saved from the page: a workbook of its help, its notes and its money.
  await page.getByTestId('trip-export').click();
  const saving = page.waitForEvent('download');
  await page.getByRole('menuitem', { name: 'Save as .xlsx' }).click();
  const download = await saving;
  const file = await download.path();
  const workbook = readFileSync(file);
  expect(sheetNames(workbook)).toEqual(['00_안내', '1_일정_노트', '2_경비_정산']);

  // Written back over the trip: what the page says it read, and the trip as it was.
  await page.getByTestId('trip-export').click();
  const choosing = page.waitForEvent('filechooser');
  await page.getByRole('menuitem', { name: 'Write a workbook over this trip…' }).click();
  await (await choosing).setFiles(file);
  await expect(page.getByTestId('trip-imported')).toContainText(
    'Read from the workbook: 5 notes, 1 expenses, 1 travelers',
  );
  expect(shapeOf(await snapshot(api, trip.workspaceId, trip.tripId))).toEqual(before);
  await expect(page.getByTestId('trip-note-body')).toContainText('Gyeongbokgung', {
    timeout: 20_000,
  });

  // Read into a new trip: the same notes, places and money.
  const imported = await api.post(`/api/v1/w/${trip.workspaceId}/trips/import-xlsx`, {
    multipart: {
      file: {
        name: 'seoul.xlsx',
        mimeType: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
        buffer: workbook,
      },
    },
  });
  expect(imported.ok()).toBe(true);
  const made = (await imported.json()) as Schemas['TripImportResult'];
  expect(made.warnings).toEqual([]);
  expect(shapeOf(await snapshot(api, trip.workspaceId, made.container.id))).toEqual(before);
  await api.dispose();
  expect(errors).toEqual([]);
});
