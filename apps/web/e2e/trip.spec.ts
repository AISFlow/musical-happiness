/**
 * A trip, end to end, on the in-memory backend (the shared trip page on
 * answers of its own, as a link reader has no session): made from the window
 * of new things with its notes; the notes down the side, today's open, the
 * way between the places a day's note names, and the map of them, which
 * follows what is typed in the note's room; a day added, renamed, dated and
 * deleted; a workbook's notice; a day's costs shared among those there that
 * day, a budget and what is left of it; the settings; a reader who may only
 * read; the companions' link and their page; today's trip on the hub; and
 * the stage, one pane at a time on a phone, two on a laptop, three on a large
 * monitor. Every name, place, number and code is made up.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { openApp, showSidebar, sidebar } from './shell.support.ts';
import { goInside } from './wiki.support.ts';
import {
  noteItem,
  openSeededTrip,
  overflowOf,
  snapshotOf,
  tripScreen,
  type SeededTrip,
} from './trip.support.ts';

test.use({ timezoneId: 'Asia/Seoul', locale: 'en-US' });

interface Snapshot {
  notes: { id: string; title: string; sectionKind: string; dayDate?: string | null }[];
  extractedPlaces: { label: string; noteId: string }[];
  container: { id: string; title: string };
}

/** The editor of the open note, once its room has given it the document. */
async function noteEditor(page: Page): Promise<Locator> {
  const body = page.getByTestId('trip-note-body');
  await expect(body).toHaveAttribute('data-editor', 'ready', { timeout: 15_000 });
  return body.locator('[contenteditable="true"]').first();
}

/** Opens a pane on a narrow screen, where the tabs choose it; beside the others, it is there. */
async function showPane(page: Page, pane: 'notes' | 'map' | 'money'): Promise<void> {
  const tab = page.getByTestId(`trip-tab-${pane}`);
  if (await tab.isVisible()) await tab.click();
}

test('a trip is made from + New with its overview, a day and its Plan B', async ({ page }) => {
  await openApp(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await expect(picker.getByTestId('new-trip-xlsx')).toHaveCount(0);
  await expect(picker.getByTestId('new-trip-template-xlsx')).toHaveCount(0);
  await picker.getByTestId('new-title').fill('Spring Trip');
  await picker.getByTestId('new-trip').click();
  await expect(page).toHaveURL(/\/w\/[^/]+\/trips\/[^/?]+$/);
  await expect(page.getByTestId('trip-title')).toContainText('Spring Trip');
  await expect(page.getByTestId('trip-workbook-bar')).toBeVisible();
  await expect(page.getByTestId('trip-note-item')).toHaveCount(3);
  await expect(page.getByTestId('trip-note-item').nth(1)).toHaveAttribute('data-section', 'day');
  // The day is open: the trip has no dates yet, and the first day is shown.
  await expect(page.getByTestId('trip-note-item').nth(1)).toHaveAttribute('aria-current', 'page');
  await expect(page.getByTestId('trip-map-empty')).toBeAttached();
});

test('a trip read from a workbook says what it read and what it left out', async ({ page }) => {
  await openApp(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await picker.getByTestId('new-trip').click();
  await expect(page).toHaveURL(/\/w\/[^/]+\/trips\/[^/?]+$/);
  const bar = page.getByTestId('trip-workbook-bar');
  await expect(bar).toBeVisible();
  const templateButton = bar.getByTestId('trip-template-xlsx');
  await expect(templateButton).toBeVisible();
  const [download] = await Promise.all([page.waitForEvent('download'), templateButton.click()]);
  expect(download.suggestedFilename()).toBe('trip-template.xlsx');
  await page.getByTestId('trip-replace-xlsx').setInputFiles({
    name: 'synthetic-trip.xlsx',
    mimeType: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    buffer: Buffer.from('PK synthetic workbook'),
  });
  await expect(page.getByTestId('trip-title')).toContainText('synthetic-trip');
  await expect(page.getByTestId('trip-workbook-bar')).toHaveCount(0);
  const notice = page.getByTestId('trip-notice');
  // The memory backend reads no workbook: the trip has the notes a trip is made with.
  await expect(notice.getByTestId('trip-imported')).toContainText('3 notes, 0 expenses');
  await notice.getByTestId('trip-import-skipped').locator('summary').click();
  await expect(notice.getByTestId('trip-import-skipped')).toContainText(
    'workbook_not_read_in_memory',
  );
  await notice.getByRole('button').click();
  await expect(page.getByTestId('trip-notice')).toHaveCount(0);
});

test('the notes: today’s open, its way between places, and the map of it or of all days', async ({
  page,
}) => {
  const trip = await openSeededTrip(page);
  await expect(page.getByTestId('trip-note')).toHaveAttribute('data-note', trip.notes.days[0]);
  await expect(page).toHaveURL(new RegExp(`/trips/${trip.tripId}$`));
  // Down the side or along the top: the five notes, the first day's with its places and task.
  await expect(page.getByTestId('trip-note-item')).toHaveCount(5);
  const first = noteItem(page, 'Day 1');
  await expect(first).toHaveAttribute('aria-current', 'page');
  await expect(first).toContainText('Places: 3');
  await expect(first).toContainText('☑ 0/1');
  // The way of the day: two legs and their sum.
  const route = page.getByTestId('trip-note-route');
  await expect(route).toContainText('①→②');
  await expect(route).toContainText('②→③');
  await expect(route).toContainText('Σ');
  // The map: the day's three places, the lodging of the overview, the Plan B in reserve.
  await showPane(page, 'map');
  await expect(page.getByTestId('trip-map-pin')).toHaveCount(3);
  await expect(page.getByTestId('trip-map-lodging')).toHaveCount(1);
  await expect(page.getByTestId('trip-map-planb')).toHaveCount(1);
  await page.getByTestId('trip-map-whole').click();
  await expect(page.getByTestId('trip-map-pin')).toHaveCount(4);
  // Another note chosen is in the address, and shown.
  await showPane(page, 'notes');
  await noteItem(page, 'Day 2').click();
  await expect(page).toHaveURL(new RegExp(`\\?note=${trip.notes.days[1]}$`));
  await expect(page.getByTestId('trip-note')).toHaveAttribute('data-note', trip.notes.days[1]);
  await expect(page.getByTestId('trip-note-route')).toHaveCount(0);
});

test('what is typed in a note’s room is on the map at once, and on the trip once written', async ({
  page,
}) => {
  const trip = await openSeededTrip(page, '', {});
  const editor = await noteEditor(page);
  await editor.click();
  await page.keyboard.press('ControlOrMeta+End');
  await page.keyboard.press('Enter');
  await page.keyboard.type('17:30 Synthetic Pier 33.5200, 126.5400');
  await showPane(page, 'map');
  await expect(page.getByTestId('trip-map-pin')).toHaveCount(4);
  await expect(noteItem(page, 'Day 1')).toContainText('Places: 4');
  await expect
    .poll(
      async () =>
        (await snapshotOf<Snapshot>(page, trip)).extractedPlaces.map((place) => place.label),
      { timeout: 15_000 },
    )
    .toContain('Synthetic Pier');
});

test('a day is added after the last, renamed, dated, and deleted once confirmed', async ({
  page,
}) => {
  const trip = await openSeededTrip(page);
  await page.getByTestId('trip-note-add-day').click();
  await expect(page.getByTestId('trip-note-item')).toHaveCount(6);
  const added = noteItem(page, 'Day 4');
  await expect(added).toHaveAttribute('aria-current', 'page');
  // The day after the last day's.
  const after = new Date(Date.parse(`${trip.days[2]}T00:00:00Z`) + 86_400_000)
    .toISOString()
    .slice(0, 10);
  await expect(page.getByTestId('trip-note-day')).toHaveValue(after);
  // An added day has no title: the reader's language names it.
  const title = page.getByTestId('trip-note-title');
  await expect(title).toHaveValue('');
  await expect(title).toHaveAttribute('placeholder', 'Day 4');
  await title.fill('   ');
  await title.press('Enter');
  await expect(title).toHaveValue('');
  await title.fill('Rest day');
  await title.press('Enter');
  await expect(noteItem(page, 'Rest day')).toBeVisible();
  await page.getByTestId('trip-note-day').fill(trip.days[2]);
  await page.getByTestId('trip-note-day').blur();
  await expect
    .poll(
      async () =>
        (await snapshotOf<Snapshot>(page, trip)).notes.find((note) => note.title === 'Rest day')
          ?.dayDate,
    )
    .toBe(trip.days[2]);
  await page.getByTestId('trip-note-delete').click();
  const confirm = page.getByRole('alertdialog');
  await expect(confirm).toContainText('Rest day');
  await confirm.getByRole('button', { name: 'Delete' }).click();
  await expect(page.getByTestId('trip-note-item')).toHaveCount(5);
  await expect(noteItem(page, 'Rest day')).toHaveCount(0);
});

test('a day whose title is cleared goes back to the name the reader’s language gives it', async ({
  page,
}) => {
  const trip = await openSeededTrip(page);
  await noteItem(page, 'Day 2').click();
  await expect(page.getByTestId('trip-note')).toHaveAttribute('data-note', trip.notes.days[1]);
  const title = page.getByTestId('trip-note-title');
  await title.fill('Hallasan');
  await title.press('Enter');
  await expect(noteItem(page, 'Hallasan')).toBeVisible();
  await title.fill('');
  await title.press('Enter');
  await expect(noteItem(page, 'Day 2')).toBeVisible();
  await expect(noteItem(page, 'Hallasan')).toHaveCount(0);
  await expect(title).toHaveValue('');
  await expect(title).toHaveAttribute('placeholder', 'Day 2');
  await expect
    .poll(
      async () =>
        (await snapshotOf<Snapshot>(page, trip)).notes.find(
          (note) => note.id === trip.notes.days[1],
        )?.title,
    )
    .toBe('');
});

test('the money: a day shared among those there that day, rates, and a payer kept', async ({
  page,
}) => {
  const trip = await openSeededTrip(page, '?tab=money');
  const balances = page.getByTestId('trip-balances');
  await expect(balances).toContainText('Cho');
  await expect(balances).toContainText('₩30,000');
  const transfers = page.getByTestId('trip-transfer');
  await expect(transfers).toHaveCount(2);
  await expect(transfers.first()).toContainText('Cho');
  await expect(transfers.first()).toContainText('₩15,000');
  await expect(page.getByTestId('trip-settle-total')).toContainText('₩180,000');

  // A saved rate can be put right; one that is not a rate is told and not saved.
  const usd = page.locator('[data-testid="trip-rate"][data-currency="USD"]');
  const rate = usd.getByTestId('trip-rate-input');
  await expect(rate).toHaveValue('1350');
  await rate.fill('abc');
  await usd.getByTestId('trip-rate-save').click();
  await expect(usd.getByTestId('trip-rate-problem')).toBeVisible();
  await rate.fill('1,400');
  await usd.getByTestId('trip-rate-save').click();
  await expect(usd.getByTestId('trip-rate-problem')).toHaveCount(0);
  await expect
    .poll(
      async () =>
        (await snapshotOf<{ settings: { exchangeRates: Record<string, number> } }>(page, trip))
          .settings.exchangeRates.USD,
    )
    .toBe(1400);

  // Another changes who paid while the drawer is open: a new title saved leaves the payer theirs.
  interface Expenses {
    expenses: { id: string; title: string; paidByTravelerId: string | null }[];
    travelers: { id: string; name: string }[];
  }
  const before = await snapshotOf<Expenses>(page, trip);
  const fuel = before.expenses.find((one) => one.title === 'Fuel');
  const cho = before.travelers.find((one) => one.name === 'Cho');
  await page
    .getByTestId('trip-expense')
    .filter({ hasText: 'Fuel' })
    .getByRole('button', { name: /Fuel/ })
    .click();
  const drawer = page.getByTestId('trip-expense-drawer');
  await expect(drawer.getByTestId('trip-expense-title')).toHaveValue('Fuel');
  await page.evaluate(
    async ({ workspaceId, tripId, expenseId, payer }) => {
      const dev = (
        window as unknown as {
          fvociDev: {
            backend: { trips(): Promise<{ patch(...args: unknown[]): Promise<unknown> }> };
          };
        }
      ).fvociDev;
      const trips = await dev.backend.trips();
      await trips.patch(workspaceId, tripId, 'expenses', expenseId, { paidByTravelerId: payer });
    },
    { ...trip, expenseId: fuel?.id, payer: cho?.id },
  );
  await drawer.getByTestId('trip-expense-title').fill('Fuel and tolls');
  await drawer.getByTestId('trip-expense-save').click();
  await expect(drawer).toBeHidden();
  await expect
    .poll(async () => {
      const after = await snapshotOf<Expenses>(page, trip);
      const saved = after.expenses.find((one) => one.id === fuel?.id);
      return [saved?.title, saved?.paidByTravelerId];
    })
    .toEqual(['Fuel and tolls', cho?.id]);
});

test('a budget: what is not an amount is refused, and what is left of it is told', async ({
  page,
}) => {
  await openSeededTrip(page, '?tab=money');
  await page.getByTestId('trip-settings').click();
  const drawer = page.getByTestId('trip-settings-drawer');
  await drawer.getByTestId('trip-budget').fill('a lot');
  await drawer.getByTestId('trip-settings-save').click();
  await expect(drawer.getByTestId('trip-budget-invalid')).toBeVisible();
  await expect(drawer.getByTestId('trip-budget')).toHaveAttribute('aria-invalid', 'true');
  await drawer.getByTestId('trip-budget').fill('200,000');
  await drawer.getByTestId('trip-settings-save').click();
  await expect(drawer).toBeHidden();
  await expect(page.getByTestId('trip-budget-left')).toContainText('₩20,000');
  await page.getByTestId('trip-settings').click();
  await drawer.getByTestId('trip-budget').fill('150000');
  await drawer.getByTestId('trip-settings-save').click();
  await expect(drawer).toBeHidden();
  await expect(page.getByTestId('trip-budget-left')).toContainText('₩30,000 over');
  await page.getByTestId('trip-settings').click();
  await drawer.getByTestId('trip-start-date').fill('');
  await drawer.getByTestId('trip-end-date').fill('');
  await drawer.getByTestId('trip-budget').fill('');
  await drawer.getByTestId('trip-settings-save').click();
  await expect(drawer).toBeHidden();
  await expect(page.getByTestId('trip-budget-left')).toHaveCount(0);
});

test('settings: a save keeps what another changed meanwhile, and rates follow the home currency', async ({
  page,
}) => {
  const trip = await openSeededTrip(page);
  await page.getByTestId('trip-settings').click();
  const drawer = page.getByTestId('trip-settings-drawer');
  await expect(drawer.getByTestId('trip-home-currency')).toHaveValue('KRW');
  // Another hides the expenses from the public link while the drawer is open.
  await page.evaluate(async ({ workspaceId, tripId }) => {
    const dev = (
      window as unknown as {
        fvociDev: {
          backend: { trips(): Promise<{ putSettings(...args: unknown[]): Promise<unknown> }> };
        };
      }
    ).fvociDev;
    await (await dev.backend.trips()).putSettings(workspaceId, tripId, { shareHideExpenses: true });
  }, trip);
  await drawer.getByTestId('trip-home-currency').fill('USD');
  await drawer.getByTestId('trip-settings-save').click();
  await expect(drawer).toBeHidden();
  type Settings = {
    settings: {
      homeCurrency: string;
      shareHideExpenses: boolean;
      exchangeRates: Record<string, number>;
    };
  };
  await expect
    .poll(async () => (await snapshotOf<Settings>(page, trip)).settings)
    .toMatchObject({
      homeCurrency: 'USD',
      shareHideExpenses: true,
      exchangeRates: { KRW: 0.000740741 },
    });
  const { exchangeRates } = (await snapshotOf<Settings>(page, trip)).settings;
  expect(exchangeRates).not.toHaveProperty('USD');
});

test('a member who may only read reads the notes and has no control to change', async ({
  page,
}) => {
  await openSeededTrip(page, '', { readOnly: true });
  await expect
    .poll(() => page.evaluate(() => (window as { readOnlyAsked?: boolean }).readOnlyAsked))
    .toBe(true);
  await expect(page.getByTestId('trip-note-body')).toContainText('Sample Lookout');
  for (const absent of [
    'trip-note-add-day',
    'trip-note-delete',
    'trip-note-day',
    'trip-settings',
    'trip-add-expense',
  ]) {
    await expect(page.getByTestId(absent)).toHaveCount(0);
  }
  await expect(page.getByTestId('trip-note-title')).not.toHaveAttribute('value');
  await expect(page.getByTestId('trip-note-body').locator('[contenteditable="true"]')).toHaveCount(
    0,
  );
  await showPane(page, 'money');
  await expect(page.locator('[data-testid="trip-rate"][data-currency="USD"]')).toContainText(
    '1 USD = 1350 KRW',
  );
  await expect(page.getByTestId('trip-rate-input')).toHaveCount(0);
});

test('an organization’s map key lets a trip show the service’s picture of the day shown', async ({
  page,
}) => {
  await openApp(page, '/?org=1');
  await showSidebar(page);
  const orgHref = await sidebar(page).getByTestId('open-organization').getAttribute('href');
  await goInside(page, orgHref ?? '');
  const geo = page.getByTestId('org-geo');
  await expect(geo.getByTestId('org-geo-key-state')).toBeVisible();
  await geo.getByTestId('org-geo-key').fill('synthetic-key-0042');
  await geo.getByTestId('org-geo-enabled').click();
  await geo.getByTestId('org-geo-save').click();
  await expect(geo.getByTestId('org-geo-key-state')).toContainText('0042');

  const trip = await openSeededTrip(page, '', { opened: true });
  // The memory backend has no map service: its picture says which day it was asked for.
  await page.evaluate(async () => {
    const dev = (window as unknown as { fvociDev: { backend: { trips(): Promise<object> } } })
      .fvociDev;
    const trips = (await dev.backend.trips()) as {
      staticMap: (ws: string, id: string, ask: { day?: string }) => Promise<Blob>;
    };
    const asked: string[] = [];
    (window as unknown as { asked: string[] }).asked = asked;
    trips.staticMap = (_ws, _id, ask) => {
      asked.push(ask.day ?? 'all');
      return Promise.resolve(
        new Blob(['<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>'], {
          type: 'image/svg+xml',
        }),
      );
    };
  });
  const asked = () => page.evaluate(() => (window as unknown as { asked: string[] }).asked);
  await showPane(page, 'map');
  const map = page.getByTestId('trip-map');
  await map.getByTestId('trip-map-picture-toggle').click();
  await expect(map.getByTestId('trip-map-picture')).toBeVisible();
  await expect.poll(asked).toEqual([trip.days[0]]);
  await page.getByTestId('trip-map-whole').click();
  await expect.poll(asked).toEqual([trip.days[0], 'all']);
});

test('today shows the trip under way with today’s note, and opens it there', async ({ page }) => {
  const trip = await openSeededTrip(page);
  await goInside(page, '/today');
  const card = page.getByTestId('today-trip');
  await expect(card).toContainText('Synthetic Coast Trip');
  await expect(card.getByTestId('today-trip-note')).toContainText('Day 1');
  await expect(card).toContainText('0/1');
  await card.click();
  await expect(page).toHaveURL(new RegExp(`/trips/${trip.tripId}\\?note=${trip.notes.days[0]}$`));
  await expect(page.getByTestId('trip-note')).toHaveAttribute('data-note', trip.notes.days[0]);
});

test('the companions’ link, and the trip read by it without signing in', async ({ page }) => {
  const trip = await openSeededTrip(page);
  await page.getByTestId('trip-share').click();
  const dialog = page.getByTestId('trip-share-dialog');
  await dialog.getByTestId('share-public').click();
  await expect(dialog.getByTestId('share-link')).toHaveValue(
    new RegExp(`/shared/${trip.tripId}\\?r=`),
  );
  const shared = await sharedJson(page, trip);
  await page.route('**/api/v1/**', async (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname === `/api/v1/shared/${trip.tripId}`)
      await route.fulfill({ json: shared.container });
    else if (pathname === `/api/v1/shared/${trip.tripId}/trip`)
      await route.fulfill({ json: shared });
    else await route.fulfill({ status: 404, json: { detail: 'not found' } });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/shared/${trip.tripId}?r=synthetic-token`);
  await expect(page.getByTestId('shared-trip')).toBeVisible();
  await expect(page.getByTestId('trip-title')).toContainText('Synthetic Coast Trip');
  await expect(page.getByTestId('trip-note-item')).toHaveCount(5);
  // The overview is first; a companion reads the notes as they were read, and changes nothing.
  await expect(page.getByTestId('trip-note-body')).toContainText('Example Inn');
  await noteItem(page, 'Day 1').click();
  await expect(page.getByTestId('trip-note-body')).toContainText('Sample Lookout');
  for (const absent of ['trip-note-add-day', 'trip-settings', 'trip-share', 'trip-export']) {
    await expect(page.getByTestId(absent)).toHaveCount(0);
  }
  await expect(page.locator('[data-testid="trip-screen"] [contenteditable="true"]')).toHaveCount(0);
  await page.getByTestId('trip-tab-map').click();
  await expect(page.getByTestId('trip-map-pin')).toHaveCount(3);
  expect(await overflowOf(page)).toBeLessThanOrEqual(0);
  await page.getByTestId('trip-tab-money').click();
  await expect(page.getByTestId('trip-settle-total')).toBeVisible();
  expect(await overflowOf(page)).toBeLessThanOrEqual(0);

  // A change is read again when the page comes back into view.
  shared.notes.push({ ...shared.notes[0], id: 'note-new', title: 'Rainy day ideas', order: 'z' });
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await page.getByTestId('trip-tab-notes').click();
  await expect(noteItem(page, 'Rainy day ideas')).toBeVisible();
});

test.describe('the stage', () => {
  for (const { width, height, panes } of [
    { width: 390, height: 844, panes: 1 },
    { width: 1280, height: 800, panes: 2 },
    { width: 1920, height: 1080, panes: 3 },
    { width: 2560, height: 1440, panes: 3 },
  ]) {
    test(`${String(width)} px wide shows ${String(panes)} pane(s), each scrolled on its own`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height });
      await openSeededTrip(page);
      /** The boxes of the panes shown side by side: the notes, the note, the map and money. */
      const columns = () =>
        page.evaluate(() => {
          const shown = (id: string) => {
            const box = document.querySelector(`[data-testid="${id}"]`)?.getBoundingClientRect();
            return box && box.width > 0 && box.height > 0 ? box : undefined;
          };
          const boxes = [shown('trip-notes-nav'), shown('trip-note'), shown('trip-map-pane')];
          return new Set(boxes.flatMap((box) => (box ? [Math.round(box.left)] : []))).size;
        });
      expect(await columns()).toBe(panes);
      expect(await overflowOf(page)).toBeLessThanOrEqual(0);
      expect(
        await tripScreen(page).evaluate((screen) => screen.scrollWidth - screen.clientWidth),
      ).toBeLessThanOrEqual(0);
      if (panes === 1) {
        // A phone: the tabs choose the pane, each in the address.
        await expect(page.getByTestId('trip-map-pane')).toBeHidden();
        await page.getByTestId('trip-tab-map').click();
        await expect(page).toHaveURL(/tab=map/);
        await expect(page.getByTestId('trip-map-pane')).toBeVisible();
        await expect(page.getByTestId('trip-note')).toBeHidden();
        await page.getByTestId('trip-tab-money').click();
        await expect(page.getByTestId('trip-money-pane')).toBeVisible();
        expect(await overflowOf(page)).toBeLessThanOrEqual(0);
        return;
      }
      await expect(page.getByTestId('trip-tab-map')).toBeHidden();
      // A long note scrolls in its own pane: the map stays where it is.
      const editor = await noteEditor(page);
      await editor.click();
      await page.keyboard.press('ControlOrMeta+End');
      for (let line = 0; line < 60; line += 1) await page.keyboard.press('Enter');
      const map = page.getByTestId('trip-map-pane');
      const before = await map.boundingBox();
      await page.getByTestId('trip-note').evaluate((el) => {
        el.scrollTop = 2000;
      });
      await expect.poll(async () => (await map.boundingBox())?.y).toBe(before?.y);
      expect(await overflowOf(page)).toBeLessThanOrEqual(0);
    });
  }
});

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

  test('every control of every pane and drawer is at least 44 px to the finger', async ({
    page,
  }) => {
    await openSeededTrip(page);
    const small: string[] = [];
    const sweep = async (where: string, within?: string) => {
      small.push(...(await smallTargets(page, within)).map((one) => `${where}: ${one}`));
    };
    const drawer = async (opener: Locator, id: string) => {
      await opener.click();
      const sheet = page.getByTestId(id);
      await expect(sheet).toBeVisible();
      await sweep(id, id);
      await sheet.getByTestId('trip-drawer-close').click();
      await expect(sheet).toBeHidden();
    };
    for (const pane of ['notes', 'map', 'money'] as const) {
      await page.getByTestId(`trip-tab-${pane}`).click();
      await expect(page.getByTestId(`trip-tab-${pane}`)).toHaveAttribute('aria-selected', 'true');
      // Until its room and the editor are there, the note is drawn as it was read, its task
      // boxes outside the editor that the sweep leaves out: the sweep waits for the editor.
      if (pane === 'notes') await noteEditor(page);
      await sweep(pane);
    }
    await drawer(page.getByTestId('trip-settings'), 'trip-settings-drawer');
    await drawer(page.getByTestId('trip-add-expense'), 'trip-expense-drawer');
    await drawer(page.getByTestId('trip-add-traveler'), 'trip-traveler-drawer');
    expect(small).toEqual([]);
  });

  test('empty-trip workbook quick-start bar fits 390px with >= 44px touch targets', async ({
    page,
  }) => {
    await openApp(page);
    await showSidebar(page);
    await sidebar(page).getByTestId('add-board').click();
    await page.getByTestId('template-picker').getByTestId('new-trip').click();
    await expect(page.getByTestId('trip-workbook-bar')).toBeVisible();
    await noteEditor(page);
    expect(await overflowOf(page)).toBeLessThanOrEqual(0);
    expect(await smallTargets(page)).toEqual([]);
  });
});

/** The trip as the server gives it to a reader by the link: no geo status, a container of the wire. */
async function sharedJson(page: Page, trip: SeededTrip) {
  const snapshot = await snapshotOf<
    Snapshot & { notes: Record<string, unknown>[]; geoStatus?: unknown }
  >(page, trip);
  const { geoStatus: _geo, container, ...rest } = snapshot;
  return {
    ...rest,
    container: {
      id: container.id,
      workspaceId: '',
      kind: 'trip',
      title: container.title,
      visibility: 'private',
      icon: '✈️',
      description: '',
      cardProperties: [],
      properties: {},
      createdBy: '',
      modifiedBy: '',
      createdAt: 1,
      updatedAt: 1,
    },
  };
}

/** The controls of the trip shorter or narrower than a finger, named by test id or text. */
function smallTargets(page: Page, within = 'trip-screen'): Promise<string[]> {
  return page.evaluate(
    (root) =>
      [
        ...document.querySelectorAll<HTMLElement>(
          `[data-testid="${root}"] :is(button, a[href], input:not([type="hidden"]), select, [role="switch"], [role="tab"], [role="button"])`,
        ),
      ].flatMap((control) => {
        // A switch or a box to tick is reached by its label.
        const labelled =
          control.getAttribute('role') === 'switch' ||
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
