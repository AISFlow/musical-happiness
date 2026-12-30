/**
 * The pages anybody opens, over answers of the server written here: the preview these
 * tests run on has none. A published site is read, copied and searched, an intake form
 * filled in and loaded again, and a slot booked on two clocks, on each screen and by keys.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type Locator, type Page } from '@playwright/test';

import type { Schemas } from '../src/lib/api/convert.ts';

test.use({ locale: 'en-US', timezoneId: 'America/New_York' });

const PAGE_IDS = ['01930000-0000-7000-8000-00000000a001', '01930000-0000-7000-8000-00000000a002'];
const [HOME = '', PLAN = ''] = PAGE_IDS;
const WEEK = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Weekend'];

const paragraph = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });
const section = (title: string, lines: number) => [
  { type: 'heading', attrs: { level: 2 }, content: [{ type: 'text', text: title }] },
  ...Array.from({ length: lines }, (_, at) => paragraph(`${title} line ${at + 1} of the plan.`)),
];
const BODIES: Record<string, unknown> = {
  [HOME]: {
    type: 'doc',
    content: [paragraph('Start here.'), ...section('First', 12), ...section('Second', 40)],
  },
  [PLAN]: {
    type: 'doc',
    content: [
      ...WEEK.flatMap((day) => section(day, 12)),
      paragraph('Hand in the checklist <b>by hand</b>.'),
    ],
  },
};

const FORM: Schemas['PublicBoardForm'] = {
  title: 'Report a problem',
  description: 'Tell us what broke.',
  titleFieldLabel: 'Summary',
  submitLabel: '',
  thankYouMessage: 'We read every one.',
  consentRequired: true,
  consentText: 'You may write back to me.',
  consentDigest: 'a'.repeat(64),
  showBadge: false,
  fields: [
    {
      propertyId: 'kind',
      label: 'Kind',
      helpText: '',
      required: false,
      type: 'select',
      options: [{ id: 'bug', label: 'Bug', color: 'blue' }],
    },
    {
      propertyId: 'steps',
      label: 'Steps',
      helpText: '',
      required: true,
      type: 'text',
      options: [],
      showWhen: { propertyId: 'kind', equalsOptionId: 'bug' },
    },
    ...Array.from({ length: 8 }, (_, at) => ({
      propertyId: `more-${at}`,
      label: `Detail ${at + 1}`,
      helpText: '',
      required: at === 7,
      type: 'text' as const,
      options: [],
    })),
  ],
};

const HALF = 30 * 60_000;
/** 10:00 in Seoul on Monday 14 December 2026, 20:00 the day before in New York. */
const FIRST = Date.UTC(2026, 11, 14, 1);
const BOOKING: Schemas['PublicBookingPage'] = {
  title: 'Office hours',
  description: 'Bring your draft.',
  timeZone: 'Asia/Seoul',
  slotMinutes: 30,
  slots: Array.from({ length: 6 }, (_, day) =>
    Array.from({ length: 5 }, (_none, at) => FIRST + day * 24 * 60 * 60_000 + at * HALF),
  )
    .flat()
    .map((start) => ({ start, end: start + HALF })),
};

/** Answers for the server; what a form was sent is in `sent`. */
async function serve(page: Page): Promise<{ sent: unknown[]; errors: string[] }> {
  const sent: unknown[] = [];
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.addInitScript(() => {
    const copied: string[] = [];
    Object.assign(window, { copied });
    const writeText = (text: string) => Promise.resolve(void copied.push(text));
    Object.defineProperty(navigator, 'clipboard', { value: { writeText } });
  });
  const site = '**/api/v1/public/sites/handbook';
  await page.route(site, (route) =>
    route.fulfill({
      json: {
        ...{ slug: 'handbook', siteTitle: 'Handbook', siteDescription: '', icon: '' },
        ...{ containerKind: 'wiki', allowSearch: true, allowTemplateClone: false },
        ...{ allowIndexing: false, cards: [], cardsComplete: true, updatedAt: 1 },
        pages: PAGE_IDS.map((id, at) => ({
          ...{ id, parentId: '', order: `a${at}`, icon: '' },
          title: at === 0 ? 'Welcome' : 'Plan',
        })),
      },
    }),
  );
  await page.route(`${site}/pages/*`, (route) => {
    const id = new URL(route.request().url()).pathname.split('/').at(-1) ?? '';
    const title = id === HOME ? 'Welcome' : 'Plan';
    return route.fulfill({ json: { id, title, icon: '', body: BODIES[id] } });
  });
  await page.route(`${site}/search?*`, (route) => {
    const snippet =
      'line 11 of the plan. Weekend line 12 of the plan. Hand in the checklist <b>by hand</b>.';
    return route.fulfill({ json: [{ id: PLAN, title: 'Plan', snippet }] });
  });
  await page.route('**/api/v1/forms/secret', (route) => route.fulfill({ json: FORM }));
  await page.route('**/api/v1/forms/secret/*', (route) => {
    sent.push(route.request().postDataJSON());
    return route.fulfill({ json: { thankYouMessage: FORM.thankYouMessage } });
  });
  await page.route('**/api/v1/book/secret', (route) => route.fulfill({ json: BOOKING }));
  await page.route('**/api/v1/book/secret/slots', (route) => {
    const { slotStart } = route.request().postDataJSON() as { slotStart: number };
    const claimed = { id: 'b1', slotStart, slotEnd: slotStart + HALF, timeZone: BOOKING.timeZone };
    return route.fulfill({ json: claimed });
  });
  return { sent, errors };
}

const copied = (page: Page) =>
  page.evaluate(() => (window as unknown as { copied: string[] }).copied);

/** Where the top of `element` is in the window. */
const topOf = (element: Locator) => element.evaluate((one) => one.getBoundingClientRect().top);

test('a published page says how long it is, and is copied and gone through by its sections', async ({
  page,
}) => {
  const { errors } = await serve(page);
  await page.goto(`/s/handbook/${PLAN}`);
  await expect(page.getByTestId('site-reading')).toHaveText(/3 min read\s+\d+ words\s+6 sections/);
  await page.getByTestId('site-copy-markdown').click();
  await expect.poll(async () => (await copied(page))[0]).toMatch(/^# Plan\n\n## Monday\n\nMonday/);
  expect((await copied(page))[0]).toContain(String.raw`Hand in the checklist \<b>by hand\</b>.`);

  const contents = page.locator('#site-contents');
  const toggle = page.getByTestId('site-contents-toggle');
  const covers = !(await contents.isVisible());
  if (covers) await toggle.click();
  const place = contents.getByTestId('site-outline-place');
  await expect(place).toHaveText('Section 1 of 6');
  await contents.getByTestId('site-outline-filter').fill('thu');
  await page.keyboard.press('Enter');
  if (covers) await expect(contents).toBeHidden();
  const thursday = page.getByRole('heading', { name: 'Thursday' });
  await expect.poll(() => topOf(thursday)).toBeLessThan(90);
  expect(await topOf(thursday)).toBeGreaterThanOrEqual(56);
  if (covers) await toggle.click();
  await expect(place).toHaveText('Section 4 of 6');
  await page.evaluate(() => {
    window.scrollTo({ top: document.documentElement.scrollHeight });
  });
  await expect(place).toHaveText('Section 6 of 6');

  // At the address of the site, whose first page is shown, a section is gone to there.
  await page.goto('/s/handbook');
  if (covers) await toggle.click();
  const entries = await page.evaluate(() => history.length);
  await contents.getByRole('button', { name: 'Second' }).click();
  const second = page.getByRole('heading', { name: 'Second' });
  await expect.poll(() => topOf(second)).toBeLessThan(90);
  expect(await topOf(second)).toBeGreaterThanOrEqual(56);
  if (covers) await expect(second).toBeFocused();
  expect(new URL(page.url()).pathname).toBe('/s/handbook');
  expect(await page.evaluate(() => history.length)).toBe(entries);
  expect(errors).toEqual([]);
});

test('a page found by a search opens at the section that has the words', async ({ page }) => {
  await serve(page);
  await page.goto('/s/handbook');
  await expect(page.getByTestId('site-page-title')).toHaveText('Welcome');
  for (const _ of ['from another page', 'from the page itself']) {
    await page.evaluate(() => {
      window.scrollTo({ top: 0 });
    });
    await page.keyboard.press('Control+k');
    await page.getByTestId('site-search-input').fill('checklist hand');
    const snippet = page.getByTestId('site-search-snippet');
    await expect(snippet).toContainText('…');
    await expect(snippet).toContainText('checklist <b>by hand</b>.');
    await expect(snippet.locator('mark')).toHaveText(['Hand', 'checklist', 'hand']);
    await page.keyboard.press('Tab');
    await page.keyboard.press('Enter');
    await expect(page.getByTestId('site-page-title')).toHaveText('Plan');
    await expect(page.getByRole('heading', { name: 'Weekend' })).toBeInViewport();
  }
  // Words that no section has, as the title may: the page opens at its top.
  await page.keyboard.press('Control+k');
  await page.getByTestId('site-search-input').fill('syllabus');
  await page.getByTestId('site-search-hit').click();
  await expect(page.getByTestId('site-page-title')).toBeInViewport();
  expect(await page.evaluate(() => window.scrollY)).toBe(0);
});

test('an intake form counts what it needs, and has what was typed after a reload', async ({
  page,
}) => {
  const { sent, errors } = await serve(page);
  await page.goto('/forms/secret');
  const bar = page.getByTestId('intake-progress');
  await expect(bar).toHaveAttribute('aria-valuetext', '0 of 3 required');
  await page.getByTestId('intake-title').fill('Export fails');
  await page.getByLabel('Kind').selectOption('bug');
  await expect(bar).toHaveAttribute('aria-valuetext', '1 of 4 required');
  await page.getByLabel('Steps').fill('Pressed export');
  await page.getByTestId('intake-consent').check();
  await expect(bar).toHaveAttribute('aria-valuetext', '3 of 4 required');
  await page.getByTestId('intake-submit').click();
  const missing = page.getByLabel('Detail 8');
  await expect(missing).toBeFocused();
  // The bar stays in sight over the questions, and hides neither the field nor its label.
  await expect(bar).toBeInViewport();
  const barEnd = await bar.evaluate((one) => one.parentElement?.getBoundingClientRect().bottom);
  expect(await topOf(page.getByText('Detail 8'))).toBeGreaterThanOrEqual(barEnd ?? Infinity);

  await page.reload();
  await expect(page.getByTestId('intake-draft')).toContainText('Draft restored');
  await expect(page.getByLabel('Steps')).toHaveValue('Pressed export');
  await expect(page.getByTestId('intake-consent')).not.toBeChecked();
  expect(await page.evaluate(() => Object.keys(localStorage).join())).not.toContain('intake');
  // Gone back to by keys, a question above stays clear of the bar as well.
  await missing.focus();
  for (let at = 0; at < 7; at += 1) await page.keyboard.press('Shift+Tab');
  const first = page.getByLabel('Detail 1');
  await expect(first).toBeFocused();
  await expect.poll(() => topOf(first)).toBeGreaterThanOrEqual(barEnd ?? Infinity);

  await missing.fill('Always');
  await page.getByTestId('intake-consent').check();
  await page.route('**/api/v1/forms/secret/*', (route) => route.abort(), { times: 1 });
  await missing.press('Enter');
  await expect(page.getByTestId('intake-failure')).not.toBeEmpty();
  await expect(missing).toBeFocused();
  await page.getByTestId('intake-submit').click();
  await expect(page.getByTestId('intake-thanks')).toContainText('We read every one.');
  expect(sent).toHaveLength(1);
  await page.reload();
  await expect(page.getByTestId('intake-title')).toHaveValue('');
  await expect(page.getByTestId('intake-draft')).toHaveText('');
  expect(errors).toEqual([]);
});

test('a slot is found by its day, booked by keys on two clocks, and saved', async ({
  page,
}, info) => {
  const { errors } = await serve(page);
  await page.goto('/book/secret');
  await expect(page.getByTestId('booking-zone')).toHaveValue('America/New_York');
  const days = page.getByTestId('booking-day');
  await expect(days).toHaveCount(6);
  await expect(days.first()).toHaveText(/Sun\s*December 13\s*5 open/);
  await days.nth(4).focus();
  await page.keyboard.press('Enter');
  const heading = page.getByRole('heading', { name: 'Thursday, December 17' });
  await expect(heading).toBeFocused();
  await expect(heading).toBeInViewport();
  await page.keyboard.press('Tab');
  const slot = page.locator(`[data-start="${FIRST + 4 * 24 * 60 * 60_000}"]`);
  await expect(slot).toBeFocused();
  await expect(slot).toHaveText('8:00 PM');
  await expect(slot).toHaveAccessibleDescription('Host Fri, 10:00 AM');
  // Gone back to by keys, a slot stays clear of the line of the days.
  await page.locator('[data-start]').last().focus();
  for (let at = 0; at < 9; at += 1) await page.keyboard.press('Shift+Tab');
  const above = page.locator(`[data-start="${FIRST + 4 * 24 * 60 * 60_000}"]`);
  await expect(above).toBeFocused();
  const line = await days.first().evaluate((day) => day.getBoundingClientRect().bottom);
  await expect.poll(() => topOf(above)).toBeGreaterThanOrEqual(line);
  await page.keyboard.press('Enter');
  await page.getByTestId('booking-name').fill('Ada');
  await page.getByTestId('booking-email').fill('ada@example.com');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('booking-booked-host')).toContainText('Asia/Seoul (GMT+9)');
  await page.getByTestId('booking-copy').click();
  await expect
    .poll(async () => (await copied(page))[0])
    .toMatch(/^Office hours\nThu.*\(GMT-5\)\nHost’s time: Friday, December 18, 10:00 AM/);
  const saving = page.waitForEvent('download');
  await page.getByTestId('booking-invite').click();
  const invite = info.outputPath('invite.ics');
  await (await saving).saveAs(invite);
  expect(await readFile(invite, 'utf8')).toContain('DTSTART:20261218T010000Z\r\n');
  expect(errors).toEqual([]);
});

test.describe('where the browser and the host have two names for one zone', () => {
  test.use({ timezoneId: 'Asia/Kolkata' });

  test('a booking page has one clock', async ({ page }) => {
    await serve(page);
    const booking = { ...BOOKING, timeZone: 'Asia/Calcutta' };
    await page.route('**/api/v1/book/secret', (route) => route.fulfill({ json: booking }));
    await page.goto('/book/secret');
    await expect(page.locator(`[data-start="${FIRST}"]`)).toHaveAccessibleDescription('');
    const zones = page
      .getByTestId('booking-zone')
      .getByRole('option', { name: /Kolkata|Calcutta/ });
    await expect(zones).toHaveCount(1);
  });
});

test('on a phone nothing is wider than the page, and what is pressed is a finger tall', async ({
  page,
  hasTouch,
}) => {
  await serve(page);
  await page.setViewportSize({ width: 390, height: 844 });
  const pages = [
    { path: `/s/handbook/${PLAN}`, pressed: ['site-copy-markdown'] },
    { path: '/forms/secret', pressed: ['intake-submit'] },
    { path: '/book/secret', pressed: ['booking-day', 'booking-zone', 'booking-slot'] },
  ];
  for (const { path, pressed } of pages) {
    await page.goto(path);
    for (const testId of pressed) {
      const button = page.getByTestId(testId).first();
      await expect(button).toBeVisible();
      const box = await button.boundingBox();
      // A mouse in a window this narrow needs no more room than in a wide one.
      if (hasTouch) expect(box?.height ?? 0, testId).toBeGreaterThanOrEqual(44);
    }
    const over = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(over, path).toBeLessThanOrEqual(0);
  }
});
