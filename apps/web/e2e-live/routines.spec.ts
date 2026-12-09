/**
 * Routines against the real server and the built app, in a workspace of their
 * own with a second member: a habit checked in one tap and its grass, a metric
 * stepped, a past day filled in with a note, the grass walked by keyboard with
 * its tip, the team's challenge docked beside the cards on a wide page and
 * under them otherwise, two columns of cards where there is room, 44-pixel
 * targets and no sideways scroll at 390 pixels, and Today's strip checking in.
 */
import {
  expect,
  test,
  type APIRequestContext,
  type APIResponse,
  type Page,
} from '@playwright/test';

import {
  addWorkspace,
  joinWorkspace,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

const VIEWPORTS = [
  { width: 390, height: 844 },
  { width: 1280, height: 800 },
  { width: 1920, height: 1080 },
  { width: 2560, height: 1440 },
] as const;

async function made<T>(answer: Promise<APIResponse>): Promise<T> {
  const response = await answer;
  expect(response.ok(), await response.text()).toBe(true);
  return (await response.json()) as T;
}

function addDays(date: string, days: number): string {
  const at = new Date(`${date}T00:00:00Z`);
  at.setUTCDate(at.getUTCDate() + days);
  return at.toISOString().slice(0, 10);
}

async function noSidewaysScroll(page: Page): Promise<void> {
  const fits = await page.evaluate(
    () => document.documentElement.scrollWidth <= window.innerWidth + 1,
  );
  expect(fits, 'the page scrolls sideways').toBe(true);
}

async function seed(api: APIRequestContext, at: string) {
  const run = await made<Schemas['RoutineView']>(
    api.post(`${at}/routines`, {
      data: { title: 'Morning run', kind: 'check', icon: '🏃', targetDaysPerWeek: 3 },
    }),
  );
  const sleep = await made<Schemas['RoutineView']>(
    api.post(`${at}/routines`, {
      data: {
        title: 'Sleep',
        kind: 'metric',
        unit: 'h',
        targetValue: 7,
        color: 'violet',
        targetDaysPerWeek: 5,
      },
    }),
  );
  const { today } = await made<Schemas['RoutineList']>(api.get(`${at}/routines`));
  for (const back of [1, 2, 4, 8]) {
    const date = addDays(today, -back);
    await made(api.put(`${at}/routines/${run.id}/logs/${date}`, { data: { value: 1 } }));
    await made(
      api.put(`${at}/routines/${sleep.id}/logs/${date}`, { data: { value: 6 + back / 4 } }),
    );
  }
  return { run, sleep, today };
}

test('routines: one-tap days, grass by keyboard, backfilled notes, team dock, Today strip, four widths', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const alice = person('routines-a');
  const bob = person('routines-b');
  await register(base, alice);
  await register(base, bob);
  const workspaceId = addWorkspace(base, alice, 'Routines');
  joinWorkspace(base, bob, workspaceId);
  const api = await signedIn(base, alice);
  const bobApi = await signedIn(base, bob);
  const errors = watchErrors(page);
  try {
    const at = `/api/v1/w/${workspaceId}`;
    const { run, sleep, today } = await seed(api, at);
    await made(bobApi.put(`${at}/routines/${run.id}/logs/${today}`, { data: { value: 1 } }));

    await page.setViewportSize(VIEWPORTS[0]);
    await page.goto(`/w/${workspaceId}/routines`);
    await signInOnPage(page, alice);
    const screen = page.getByTestId('routines-page');
    await expect(screen).toBeVisible();
    const runCard = screen.locator(`[data-routine-id="${run.id}"]`);
    const sleepCard = screen.locator(`[data-routine-id="${sleep.id}"]`);
    await expect(runCard).toBeVisible();

    // One tap checks today: the button, the week, today's grass and, after a read
    // again, the server agree.
    const check = runCard.getByTestId('routine-check');
    const box = await check.boundingBox();
    expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
    await check.click();
    await expect(check).toHaveAttribute('aria-pressed', 'true');
    const todayCell = runCard.locator(`rect[data-date="${today}"]`);
    await expect(todayCell).toHaveAttribute('data-level', '4');
    await expect(runCard.getByTestId('routine-team')).toContainText('2 done today');
    await page.reload();
    await expect(runCard.getByTestId('routine-check')).toHaveAttribute('aria-pressed', 'true');

    // A metric steps up from nothing.
    await sleepCard.getByTestId('routine-increase').click();
    await expect(sleepCard.getByTestId('routine-value')).toContainText('1');
    await expect(sleepCard.getByTestId('routine-sparkline')).toBeVisible();
    await sleepCard.getByTestId('routine-span-90').click();
    await expect(sleepCard.getByTestId('routine-span-90')).toHaveAttribute('aria-pressed', 'true');

    // A day of the last 14 is filled in with a note.
    const past = addDays(today, -3);
    await runCard.locator(`[data-testid="routine-day"][data-date="${past}"]`).click();
    const editor = page.getByTestId('routine-day-editor');
    await expect(editor).toBeVisible();
    await editor.getByTestId('routine-day-done').check();
    await editor.getByTestId('routine-day-note').fill('Hill repeats');
    await editor.getByTestId('routine-day-save').click();
    await expect(editor).toBeHidden();
    const pastCell = runCard.locator(`rect[data-date="${past}"]`);
    await expect(pastCell).toHaveAttribute('data-level', '4');
    await expect(pastCell).toHaveAttribute('aria-label', /Hill repeats/);
    await noSidewaysScroll(page);

    for (const viewport of VIEWPORTS.slice(1)) {
      await page.setViewportSize(viewport);
      await page.goto(`/w/${workspaceId}/routines`);
      await expect(runCard).toBeVisible();
      await noSidewaysScroll(page);
      const team = screen.getByTestId('routine-team-panel');
      await expect(team.getByTestId('routine-team-row')).toHaveCount(2);
      const teamBox = await team.boundingBox();
      const runBox = await runCard.boundingBox();
      const sleepBox = await sleepCard.boundingBox();
      if (!teamBox || !runBox || !sleepBox) throw new Error('the screen is not laid out');
      if (viewport.width >= 1920) {
        expect(teamBox.x, 'the team docks beside the cards').toBeGreaterThan(
          runBox.x + runBox.width,
        );
        expect(Math.abs(runBox.y - sleepBox.y), 'two columns of cards').toBeLessThan(2);
      } else {
        expect(teamBox.y, 'the team comes under the cards').toBeGreaterThan(sleepBox.y);
      }
    }

    // The grass by keyboard: today first, a week back with the arrow, its tip shown.
    await runCard.locator(`rect[data-date="${today}"]`).focus();
    await page.keyboard.press('ArrowLeft');
    const weekBack = runCard.locator(`rect[data-date="${addDays(today, -7)}"]`);
    await expect(weekBack).toBeFocused();
    await expect(runCard.getByTestId('routine-grass-tip')).toBeVisible();
    await page.keyboard.press('End');
    await expect(runCard.locator(`rect[data-date="${today}"]`)).toBeFocused();

    // Today's strip checks a routine in with one tap.
    await page.getByTestId('open-today-hub').click();
    const strip = page.getByTestId('today-routines');
    await expect(strip).toBeVisible();
    const stripRun = strip.locator(`[data-routine-id="${run.id}"]`);
    await expect(stripRun).toHaveAttribute('aria-pressed', 'true');
    // The button flips before the server answers: read the list only after the DELETE has.
    const cleared = page.waitForResponse(
      (answer) => answer.url().includes('/logs/') && answer.request().method() === 'DELETE',
    );
    await stripRun.click();
    await expect(stripRun).toHaveAttribute('aria-pressed', 'false');
    expect((await cleared).ok()).toBe(true);
    const list = await made<Schemas['RoutineList']>(api.get(`${at}/routines`));
    expect(list.routines.find((one) => one.id === run.id)?.todayLog ?? null).toBeNull();
    await strip.getByTestId('today-routines-all').click();
    await expect(screen).toBeVisible();
    expect(errors).toEqual([]);
  } finally {
    await api.dispose();
    await bobApi.dispose();
  }
});
