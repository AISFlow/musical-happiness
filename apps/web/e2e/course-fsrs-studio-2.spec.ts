/**
 * The learning studio in a browser, on the in-memory backend with the day held still:
 * - the flashcards' thirty days ahead, by a press and by the keyboard alone;
 * - the leeches: the way to a source, a card reworded in place, and a review of them alone;
 * - the sheets to print, opened as the files they are;
 * - today's units, one course of them shown alone.
 * All of it on a desktop and on a phone of 390 by 844.
 */
import { text } from 'node:stream/consumers';

import { expect, test, type Page } from '@playwright/test';

import { WORKSPACE } from './address.ts';
import { FIRST_BOARD_DAY, openApp } from './shell.support.ts';
import { goInside, ON_A_PAGE } from './wiki.support.ts';

test.describe.configure({ timeout: 90_000 });
test.use({ timezoneId: 'UTC' });

interface Card {
  cardKind: 'qa' | 'cloze';
  front: string;
  back: string;
  tags: string[];
  source?: { kind: 'wiki'; containerId: string; targetId: string };
}

interface Dev {
  backend: {
    accountToday(): Promise<{ today: string }>;
    fsrs(): Promise<{
      createCard(workspaceId: string, card: Card): Promise<{ id: string }>;
      reviewCard(workspaceId: string, cardId: string, rating: string): Promise<unknown>;
    }>;
    wiki: {
      createWiki(workspaceId: string, draft: object): Promise<{ id: string }>;
      createPage(wikiId: string, draft: object): Promise<{ id: string }>;
    };
    course: {
      createCourse(workspaceId: string, draft: object): Promise<{ id: string }>;
      createUnit(courseId: string, draft: object): Promise<{ id: string }>;
      putUnitSchedule(courseId: string, unitId: string, update: object): Promise<unknown>;
    };
  };
}

/** Two leeches due in ten minutes, a card due in two days, one in 21, and two new ones. */
async function openDeck(page: Page): Promise<void> {
  await page.clock.setFixedTime(FIRST_BOARD_DAY);
  await openApp(page);
  await page.evaluate(async (ws) => {
    const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
    const api = await backend.fsrs();
    const make = async (card: Card, ...ratings: string[]): Promise<void> => {
      const { id } = await api.createCard(ws, card);
      for (const rating of ratings) await api.reviewCard(ws, id, rating);
    };
    const qa = (front: string, back: string, ...tags: string[]): Card => ({
      cardKind: 'qa',
      front,
      back,
      tags,
    });
    const wiki = await backend.wiki.createWiki(ws, { title: 'Geography', visibility: 'private' });
    const { id: targetId } = await backend.wiki.createPage(wiki.id, { title: 'Capitals' });
    const lapsed = ['good', 'again', 'good', 'again'];
    const source = { kind: 'wiki', containerId: wiki.id, targetId } as const;
    const front = 'Paris is the capital of {{c1::France::country}}, not of {{c2::Spain}}.';
    await make({ cardKind: 'cloze', front, back: '', tags: ['geo'], source }, ...lapsed);
    await make(qa('2 + 2 = ?', '<b onclick="x()">4</b>', 'sums'), ...lapsed);
    await make(qa('River through Vienna?', 'The Danube', 'geo'), 'good');
    await make(qa('Longest river?', 'The Nile', 'geo'), 'easy', 'easy');
    await make(qa('New one?', 'Yes', 'sums'));
    await make(qa('New two?', 'Yes'));
  }, WORKSPACE);
  // The world never tells one moment twice: by its own clock the cards were made after the day held.
  await page.clock.setFixedTime(FIRST_BOARD_DAY.getTime() + 60_000);
  await goInside(page, `/w/${WORKSPACE}/learning/reviews/today`);
  await expect(page.getByTestId('fsrs-deck-summary')).toHaveText('2 due · 6 total');
}

/** Nothing on the page is wider than it, so nothing of it slides sideways. */
async function fitsAcross(page: Page): Promise<void> {
  const over = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(over).toBeLessThanOrEqual(0);
}

async function tellsTheDaysAhead(page: Page): Promise<void> {
  await openDeck(page);
  const toggle = page.getByTestId('fsrs-forecast-toggle');
  await toggle.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('fsrs-forecast-due-only')).toBeVisible();
  await expect(page.getByTestId('fsrs-forecast-day')).toHaveCount(0);
  await page.keyboard.press('Tab');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('fsrs-forecast-day')).toHaveCount(31);
  await expect(toggle).toBeFocused();

  const detail = page.getByTestId('fsrs-forecast-detail');
  await expect(detail).toHaveText('Wednesday, December 2 (today and overdue): 4 due');
  await page.keyboard.press('Tab');
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await expect(page.locator('[data-day="2"]')).toBeFocused();
  await expect(page.locator('[data-day="2"]')).toHaveAttribute('aria-pressed', 'true');
  await expect(detail).toHaveText('Friday, December 4: 1 due');
  await page.keyboard.press('End');
  await expect(page.locator('[data-day="30"]')).toBeInViewport();
  await expect(detail).toHaveText('Friday, January 1: 0 due');

  const mature = page.locator('[data-day="21"]');
  await mature.click();
  await expect(detail).toHaveText('Wednesday, December 23: 1 due');
  const box = await mature.boundingBox();
  expect(Math.min(box?.width ?? 0, box?.height ?? 0)).toBeGreaterThanOrEqual(23.5);
  await expect(page.getByTestId('fsrs-forecast-stage-mature')).toContainText('1');
  await expect(page.getByTestId('fsrs-forecast-stage-leeches')).toContainText('2');
  await fitsAcross(page);
}

async function rewordsAndDrillsLeeches(page: Page): Promise<void> {
  await openDeck(page);
  await expect(page.getByTestId('fsrs-leech-panel')).toHaveCount(0);
  await page.getByTestId('fsrs-filter-all').click();
  await page.getByTestId('fsrs-leech-toggle').click();
  const leech = page.getByTestId('fsrs-leech-item').filter({ hasText: 'Paris' });
  await expect(leech).toContainText('Forgotten 2×');

  const edit = leech.getByTestId('fsrs-leech-edit');
  await edit.click();
  const dialog = page.getByTestId('fsrs-edit-dialog');
  await dialog.getByTestId('fsrs-front-input').fill('The Seine runs through a capital.');
  await dialog.getByTestId('fsrs-edit-submit').click();
  await expect(dialog.getByTestId('fsrs-edit-error')).toContainText('{{c1::…}}');
  await dialog.getByTestId('fsrs-front-input').fill('Paris lies on the {{c1::Seine}}.');
  await dialog.getByTestId('fsrs-tags-input').fill('geo, rivers');
  await dialog.getByTestId('fsrs-edit-submit').click();
  await expect(dialog).toBeHidden();
  await expect(edit).toBeFocused();
  await expect(leech.getByTestId('fsrs-leech-front')).toHaveText(/Paris lies on the\s+Seine/);
  await expect(leech).toContainText('#rivers');
  await fitsAcross(page);

  await page.getByTestId('fsrs-leech-drill').click();
  await expect(page.getByTestId('fsrs-review-progress')).toHaveText('Card 1 of 2');
  for (const left of ['Card 2 of 2', undefined]) {
    await page.keyboard.press('Space');
    await page.keyboard.press('3');
    if (left) await expect(page.getByTestId('fsrs-review-progress')).toHaveText(left);
  }
  await expect(page.getByTestId('fsrs-session-total')).toHaveText('2');
  await page.getByRole('button', { name: 'Back to deck' }).last().click();
  await expect(page.getByTestId('fsrs-start-review')).toContainText('(2)');

  await leech.getByTestId('fsrs-leech-jump').click();
  await expect(page).toHaveURL(ON_A_PAGE);
}

async function savesSheets(page: Page): Promise<void> {
  await openDeck(page);
  await page.getByTestId('fsrs-filter-all').click();
  const saved = async (mode: 'study' | 'quiz') => {
    const waiting = page.waitForEvent('download');
    await page.getByTestId(`fsrs-export-sheet-${mode}`).click();
    const download = await waiting;
    expect(download.suggestedFilename()).toBe(`FVOCI ${mode} sheet 2026-12-02.html`);
    // Not by its path: the browser may be on another machine, as CI's WebKit is.
    return text(await download.createReadStream());
  };
  const all = await saved('study');
  await page.locator('[data-tag="geo"]').click();
  await expect(page.getByTestId('fsrs-shown-count')).toHaveText('3 of 6 cards');
  const quiz = await saved('quiz');

  const sheet = await page.context().newPage();
  const asked: string[] = [];
  sheet.on('request', (request) => asked.push(request.url()));
  await sheet.setContent(all);
  await expect(sheet.locator('main > ol > li')).toHaveCount(6);
  await expect(sheet.locator('mark')).toHaveText('France');
  await expect(sheet.getByText('<b onclick="x()">4</b>')).toBeVisible();
  await expect(sheet.locator('script, [onclick], img, link')).toHaveCount(0);

  await sheet.setContent(quiz);
  await sheet.emulateMedia({ media: 'print' });
  const questions = sheet.locator('main > ol');
  await expect(questions.locator('li')).toHaveCount(3);
  await expect(questions).toContainText('Paris is the capital of [country], not of Spain.');
  await expect(questions).not.toContainText('Danube');
  await expect(sheet.locator('.key')).toContainText('The Danube');
  expect(await sheet.locator('.key').evaluate((key) => getComputedStyle(key).breakBefore)).toBe(
    'page',
  );
  expect(asked).toEqual([]);
}

async function showsOneCourse(page: Page): Promise<void> {
  await page.clock.setFixedTime(FIRST_BOARD_DAY);
  await openApp(page);
  await page.evaluate(async (ws) => {
    const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
    const { today } = await backend.accountToday();
    const long = '운영체제와 컴퓨터 구조를 함께 배우는 아주 긴 이름의 학습 코스';
    for (const [title, units] of [
      ['Rust', [['Traits', 20, 'pages', '2026-11-20'] as const, ['Macros', 5, 'pages', today]]],
      [long, [['스케줄러', 45, 'minutes', today]]],
    ] as const) {
      const { id } = await backend.course.createCourse(ws, { title, visibility: 'open' });
      for (const [name, amount, amountUnit, plannedDate] of units) {
        const unit = await backend.course.createUnit(id, { title: name, amount, amountUnit });
        await backend.course.putUnitSchedule(id, unit.id, { plannedDate });
      }
    }
  }, WORKSPACE);
  await goInside(page, `/w/${WORKSPACE}/learning/today`);
  const units = page.getByTestId('learning-item-title');
  const amounts = page.getByTestId('learning-pace-amounts');
  await expect(units).toHaveCount(3);
  await expect(amounts).toHaveText('Study amount: 45 min · 25 pages');
  await fitsAcross(page);

  const chip = page.getByTestId('learning-course-chip');
  const rust = chip.filter({ hasText: 'Rust' });
  await expect(rust).toHaveText(/Overdue 1 · Today 1/);
  await rust.focus();
  await page.keyboard.press('Enter');
  await expect(rust).toHaveAttribute('aria-pressed', 'true');
  await expect(units).toHaveText(['Traits', 'Macros']);
  await expect(amounts).toHaveText('Study amount: 25 pages');

  const complete = page.getByTestId('learning-item-complete');
  await complete.first().focus();
  await page.keyboard.press('Enter');
  await expect(units).toHaveText(['Macros']);
  await expect(complete).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(units).toHaveText(['스케줄러']);
  await expect(complete).toBeFocused();
  await expect(chip).toHaveCount(0);
}

const SCENES = [
  ['tells the thirty days ahead, day by day, to a pointer and to the keyboard', tellsTheDaysAhead],
  [
    'rewords a leech in place, drills the leeches alone, and finds a source again',
    rewordsAndDrillsLeeches,
  ],
  ['saves the cards of a tag as sheets that print, and run nothing', savesSheets],
  ['shows the units of one course alone, and all of them once they are done', showsOneCourse],
] as const;

for (const [device, options] of [
  ['a desktop', { viewport: { width: 1280, height: 900 } }],
  ['a phone', { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true }],
] as const) {
  test.describe(`on ${device}`, () => {
    test.use(options);
    for (const [title, scene] of SCENES) {
      test(title, async ({ page }, testInfo) => {
        test.skip(testInfo.project.name !== 'desktop', 'the sizes are set here');
        await scene(page);
      });
    }
  });
}
