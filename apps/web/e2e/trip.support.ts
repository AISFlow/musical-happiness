/**
 * A trip for the browser tests, made in the memory backend through the dev
 * handle and opened as the app's links do: three days from the memory
 * world's today, so made with an overview, a note a day and a Plan B; the
 * first day's note names three places and a task, the second's one, the
 * overview a lodging and the Plan B a place in reserve; three travelers (one
 * joins on day 2) and two expenses. Every name, place, number and code is
 * made up.
 */
import { expect, type Locator, type Page } from '@playwright/test';

import { openApp } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

export interface SeededTrip {
  workspaceId: string;
  tripId: string;
  /** The memory world's today, the trip's first day. */
  today: string;
  days: [string, string, string];
  /** The notes made with the trip, in their order. */
  notes: { overview: string; days: [string, string, string]; planB: string };
}

interface Note {
  id: string;
  sectionKind: string;
  dayDate?: string | null;
  updatedAt: number;
}
interface TripsApi {
  createTrip(workspaceId: string, draft: object): Promise<{ id: string }>;
  putSettings(workspaceId: string, tripId: string, update: object): Promise<unknown>;
  add(workspaceId: string, tripId: string, list: string, draft: object): Promise<{ id: string }>;
  patchNote(workspaceId: string, tripId: string, noteId: string, patch: object): Promise<unknown>;
  snapshot(
    workspaceId: string,
    tripId: string,
  ): Promise<{ notes: Note[]; permissions?: Record<string, boolean> }>;
}
interface Dev {
  backend: {
    trips(): Promise<TripsApi>;
    accountToday(): Promise<{ today: string }>;
    myPermissions(id: string): Promise<Record<string, boolean>>;
  };
}

/**
 * Opens the app, makes the trip in the shared workspace, and opens it at
 * `query` (`?note=…&tab=…`). With `opened`, the app is already open (its
 * memory world kept): the trip is made in the workspace the app goes back to.
 * With `readOnly`, the reader may read the trip and not change it, as a
 * member of the role that only reads.
 */
export async function openSeededTrip(
  page: Page,
  query = '',
  { opened = false, readOnly = false }: { opened?: boolean; readOnly?: boolean } = {},
): Promise<SeededTrip> {
  if (opened) {
    await goInside(page, '/');
    await expect(page).toHaveURL(/\/w\/[^/]+/);
  } else {
    await openApp(page);
  }
  const workspaceId = new URL(page.url()).pathname.split('/')[2] ?? '';
  const seeded = await page.evaluate(async (ws) => {
    const dev = (window as unknown as { fvociDev: Dev }).fvociDev;
    const { today } = await dev.backend.accountToday();
    const plus = (n: number): string =>
      new Date(Date.parse(`${today}T00:00:00Z`) + n * 86_400_000).toISOString().slice(0, 10);
    const days: [string, string, string] = [today, plus(1), plus(2)];
    const trips = await dev.backend.trips();
    const { id } = await trips.createTrip(ws, {
      title: 'Synthetic Coast Trip',
      visibility: 'open',
      startDate: days[0],
      endDate: days[2],
    });
    await trips.putSettings(ws, id, {
      homeCurrency: 'KRW',
      defaultTripCurrency: 'USD',
      exchangeRates: { USD: 1350 },
    });
    const { notes } = await trips.snapshot(ws, id);
    const line = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });
    const task = (text: string, checked: boolean) => ({
      type: 'taskList',
      content: [{ type: 'taskItem', attrs: { checked }, content: [line(text)] }],
    });
    const write = (note: Note | undefined, content: object[]) =>
      note
        ? trips.patchNote(ws, id, note.id, {
            readAt: note.updatedAt,
            body: { type: 'doc', content },
          })
        : Promise.reject(new Error('a note was not made'));
    const [overview, first, second, third, planB] = notes;
    await write(overview, [line('Example Inn 33.4890, 126.4983'), line('Flight XX123 · SYN4PN')]);
    await write(first, [
      line('11:50 Sample Lookout 33.4588, 126.9425'),
      line('13:20 Made-up Harbor 33.5141, 126.5297'),
      line('16:00 Pretend Market 33.4996, 126.5312'),
      task('Fill up before the ridge road', false),
    ]);
    await write(second, [line('09:00 Fictional Ridge 33.3617, 126.5292')]);
    await write(planB, [line('Hidden Falls 33.2463, 126.5545')]);
    const add = (list: string, draft: object) => trips.add(ws, id, list, draft);
    const ari = await add('travelers', { name: 'Ari' });
    const bom = await add('travelers', { name: 'Bom' });
    await add('travelers', { name: 'Cho', activeFrom: days[1] });
    await add('expenses', {
      title: 'Dinner',
      amountMinor: 90_000,
      currency: 'KRW',
      expenseDate: days[0],
      paidByTravelerId: ari.id,
      category: 'food',
    });
    await add('expenses', {
      title: 'Fuel',
      amountMinor: 90_000,
      currency: 'KRW',
      expenseDate: days[1],
      paidByTravelerId: bom.id,
      category: 'transport',
    });
    return {
      tripId: id,
      today,
      days,
      notes: {
        overview: overview?.id ?? '',
        days: [first?.id ?? '', second?.id ?? '', third?.id ?? ''] as [string, string, string],
        planB: planB?.id ?? '',
      },
    };
  }, workspaceId);
  if (readOnly) {
    await page.evaluate(async (tripId) => {
      const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
      const asked = backend.myPermissions.bind(backend);
      backend.myPermissions = async (id: string) => {
        if (id !== tripId) return asked(id);
        (window as unknown as { readOnlyAsked?: boolean }).readOnlyAsked = true;
        return { ...(await asked(id)), canEdit: false, canShare: false };
      };
      const trips = await backend.trips();
      const readSnap = trips.snapshot.bind(trips);
      trips.snapshot = async (ws: string, id: string) => {
        const snap = await readSnap(ws, id);
        if (id !== tripId) return snap;
        (window as unknown as { readOnlyAsked?: boolean }).readOnlyAsked = true;
        return {
          ...snap,
          permissions: { ...snap.permissions, canEdit: false, canShare: false },
        };
      };
    }, seeded.tripId);
  }
  await goInside(page, `/w/${workspaceId}/trips/${seeded.tripId}${query}`);
  await expect(page.getByTestId('trip-screen')).toBeVisible();
  return { workspaceId, ...seeded };
}

export const tripScreen = (page: Page): Locator => page.getByTestId('trip-screen');
export const noteItem = (page: Page, title: string): Locator =>
  page.getByTestId('trip-note-item').filter({ hasText: title });

/** The trip as the memory backend has it now. */
export function snapshotOf<T>(page: Page, trip: SeededTrip): Promise<T> {
  return page.evaluate(
    async ({ workspaceId, tripId }) =>
      (await (window as unknown as { fvociDev: Dev }).fvociDev.backend.trips()).snapshot(
        workspaceId,
        tripId,
      ) as Promise<T>,
    trip,
  );
}

/** Whether anything of the page is wider than the window. */
export function overflowOf(page: Page): Promise<number> {
  return page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
}

/** The controls of the trip shorter or narrower than a finger, named by test id or text. */
export function smallTargets(page: Page, within = 'trip-screen'): Promise<string[]> {
  return page.evaluate(
    (root) =>
      [
        ...document.querySelectorAll<HTMLElement>(
          `[data-testid="${root}"] :is(button, a[href], input:not([type="hidden"]), select, [role="switch"], [role="tab"], [role="button"])`,
        ),
      ].flatMap((control) => {
        // A switch or a box to tick is reached by its label.
        const labelled =
          ['switch', 'checkbox'].includes(control.getAttribute('role') ?? '') ||
          (control instanceof HTMLInputElement && ['checkbox', 'radio'].includes(control.type));
        const target = labelled ? (control.closest('label') ?? control) : control;
        const box = target.getBoundingClientRect();
        const style = getComputedStyle(control);
        if (box.width === 0 || box.height === 0 || style.visibility === 'hidden') return [];
        if (control.closest('[inert], [aria-hidden="true"], .sr-only, [data-body-editor]'))
          return [];
        if (box.width >= 43.5 && box.height >= 43.5) return [];
        const name =
          control.dataset.testid ?? control.getAttribute('aria-label') ?? control.textContent;
        return [
          `${name.trim().slice(0, 30)} ${String(Math.round(box.width))}×${String(Math.round(box.height))}`,
        ];
      }),
    within,
  );
}
