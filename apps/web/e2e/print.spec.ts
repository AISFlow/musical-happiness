/**
 * Print and PDF stylesheet (`src/styles/print.css`) verified end to end under
 * `@media print` (`page.emulateMedia({ media: 'print' })`) across the four
 * document surfaces: wiki page, course unit, open card dialog, and diary.
 *
 * Runs with dark mode enabled so every test proves that:
 * 1. Shell and screen chrome (`sidebar`, `sidebar-strip`, `top-bar`, trees,
 *    dialog overlays/close buttons, diary navigation) hide via `display: none`.
 * 2. Dark theme tokens normalise to white paper (`rgb(255, 255, 255)`) and
 *    high-contrast dark ink (`rgb(17, 17, 17)`), while semantic callouts and
 *    option chips keep `print-color-adjust: exact`.
 * 3. Every scroll container unlocks to `overflow: visible` and `max-height: none`
 *    so multi-page documents and folded diary previews never clip.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { boardPath, WORKSPACE } from './address.ts';
import { diaryPage, MORNING, openDiary, year } from './diary.support.ts';
import { openApp } from './shell.support.ts';
import { goInside, wikiPath, wikiScreen } from './wiki.support.ts';

interface PrintDev {
  backend: {
    boards(workspaceId: string): Promise<{ id: string; title: string }[]>;
    views(boardId: string): Promise<{ id: string }[]>;
    createCard(
      boardId: string,
      draft: { title: string; body: object; properties?: Record<string, unknown> },
    ): Promise<{ id: string }>;
    wiki: {
      createWiki(
        workspaceId: string,
        draft: { title: string; visibility: 'open' | 'private' },
      ): Promise<{ id: string }>;
      createPage(
        wikiId: string,
        draft: { title: string },
      ): Promise<{ id: string; updatedAt: number }>;
      patchPage(
        wikiId: string,
        pageId: string,
        patch: { body: object; readAt: number },
      ): Promise<unknown>;
    };
    course: {
      createCourse(
        workspaceId: string,
        draft: { title: string; visibility: 'open' | 'private' },
      ): Promise<{ id: string }>;
      createUnit(
        courseId: string,
        draft: { title: string; kind: 'unit' },
      ): Promise<{ id: string; updatedAt: number }>;
      patchUnit(
        courseId: string,
        unitId: string,
        patch: { body: object; readAt: number },
      ): Promise<unknown>;
    };
    diary: {
      createEntry(diaryId: string, date: string): Promise<{ id: string; updatedAt: number }>;
      patchEntry(
        diaryId: string,
        entryId: string,
        patch: { body: object; readAt: number; mood?: string; weather?: string },
      ): Promise<unknown>;
    };
  };
}

function richLongBody(endMarker: string): object {
  const text = (value: string): object => ({ type: 'text', text: value });
  const paragraph = (value: string): object => ({ type: 'paragraph', content: [text(value)] });
  const filler = Array.from({ length: 34 }, (_, index) =>
    paragraph(
      `Section paragraph ${index + 1}: long-form body prose that extends well past a single viewport so multi-page print pagination lays out every line without clipping.`,
    ),
  );
  return {
    type: 'doc',
    content: [
      { type: 'heading', attrs: { level: 2 }, content: [text('Print Overview Section')] },
      {
        type: 'callout',
        attrs: { tone: 'tip' },
        content: [paragraph('Callout box preserved with exact print color adjustment.')],
      },
      {
        type: 'blockquote',
        content: [paragraph('Quoted passage kept intact across page breaks.')],
      },
      {
        type: 'codeBlock',
        attrs: { language: 'typescript' },
        content: [text('const printable = true;\nconsole.log(printable);')],
      },
      {
        type: 'table',
        content: [
          {
            type: 'tableRow',
            content: [
              { type: 'tableHeader', content: [paragraph('Item')] },
              { type: 'tableHeader', content: [paragraph('State')] },
            ],
          },
          {
            type: 'tableRow',
            content: [
              { type: 'tableCell', content: [paragraph('Print layout')] },
              { type: 'tableCell', content: [paragraph('Ready')] },
            ],
          },
        ],
      },
      ...filler,
      paragraph(endMarker),
    ],
  };
}

async function startInDarkMode(page: Page): Promise<void> {
  await page.addInitScript(() => {
    localStorage.setItem('fvoci:memory-settings', JSON.stringify({ theme: 'dark' }));
    localStorage.setItem('fvoci:display', JSON.stringify({ theme: 'dark' }));
  });
}

async function expectDarkOnScreen(page: Page): Promise<void> {
  await expect(page.locator('html')).toHaveClass(/\bdark\b/);
  const bodyBg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  expect(bodyBg).not.toBe('rgb(255, 255, 255)');
}

async function displayOf(page: Page, selector: string): Promise<string[]> {
  return page
    .locator(selector)
    .evaluateAll((elements) => elements.map((el) => getComputedStyle(el).display));
}

async function expectShellChromeHidden(page: Page): Promise<void> {
  for (const testId of ['sidebar', 'sidebar-strip', 'top-bar', 'skip-to-main']) {
    const displays = await displayOf(page, `[data-testid="${testId}"]`);
    expect(displays.length, `${testId} is mounted`).toBeGreaterThan(0);
    expect(
      displays.every((value) => value === 'none'),
      `${testId} hidden in print`,
    ).toBe(true);
  }
}

async function expectPaperColorsAndBreaks(page: Page, endText: Locator): Promise<void> {
  await expect(page.locator('html')).toHaveClass(/\bdark\b/);
  const paper = await page.evaluate(() => {
    const bodyStyle = getComputedStyle(document.body);
    const callout = document.querySelector('.doc-body .doc-callout');
    const calloutStyle = callout ? getComputedStyle(callout) : null;
    const heading = document.querySelector('.doc-body h2');
    const headingStyle = heading ? getComputedStyle(heading) : null;
    const pre = document.querySelector('.doc-body pre');
    const preStyle = pre ? getComputedStyle(pre) : null;
    const table = document.querySelector('.doc-body table');
    const tableStyle = table ? getComputedStyle(table) : null;
    return {
      bodyBg: bodyStyle.backgroundColor,
      bodyColor: bodyStyle.color,
      calloutPrintAdjust:
        calloutStyle?.getPropertyValue('print-color-adjust').trim() ||
        calloutStyle?.getPropertyValue('-webkit-print-color-adjust').trim() ||
        '',
      headingBreakAfter:
        headingStyle?.getPropertyValue('break-after').trim() ||
        headingStyle?.getPropertyValue('page-break-after').trim() ||
        '',
      preBreakInside:
        preStyle?.getPropertyValue('break-inside').trim() ||
        preStyle?.getPropertyValue('page-break-inside').trim() ||
        '',
      tableBreakInside:
        tableStyle?.getPropertyValue('break-inside').trim() ||
        tableStyle?.getPropertyValue('page-break-inside').trim() ||
        '',
    };
  });
  expect(paper.bodyBg).toBe('rgb(255, 255, 255)');
  expect(paper.bodyColor).toBe('rgb(17, 17, 17)');
  expect(paper.calloutPrintAdjust).toBe('exact');
  expect(paper.headingBreakAfter).toBe('avoid');
  expect(paper.preBreakInside).toBe('avoid');
  expect(paper.tableBreakInside).toBe('avoid');

  const endCheck = await endText.evaluate((el) => {
    const style = getComputedStyle(el);
    const rect = el.getBoundingClientRect();
    const ancestors: { tag: string; overflowY: string; maxHeight: string }[] = [];
    for (let cur: HTMLElement | null = el.parentElement; cur; cur = cur.parentElement) {
      const cs = getComputedStyle(cur);
      ancestors.push({
        tag: cur.dataset.testid ?? cur.tagName.toLowerCase(),
        overflowY: cs.overflowY,
        maxHeight: cs.maxHeight,
      });
    }
    return {
      color: style.color,
      height: rect.height,
      bottom: rect.bottom,
      viewportHeight: window.innerHeight,
      clippedAncestors: ancestors.filter(
        (item) => item.overflowY !== 'visible' || item.maxHeight !== 'none',
      ),
    };
  });
  expect(endCheck.color).toBe('rgb(17, 17, 17)');
  expect(endCheck.clippedAncestors).toEqual([]);
  expect(endCheck.height).toBeGreaterThan(0);
  expect(endCheck.bottom).toBeGreaterThan(endCheck.viewportHeight);
}

test.describe('@media print stylesheet across document surfaces', () => {
  test('prints a wiki page cleanly in dark mode without chrome or scroll clipping', async ({
    page,
  }) => {
    await startInDarkMode(page);
    await openApp(page);
    await expectDarkOnScreen(page);

    const marker = 'PRINT-END-WIKI-SENTINEL';
    const target = await page.evaluate(
      async ({ wsId, body }) => {
        const { backend } = (window as unknown as { fvociDev: PrintDev }).fvociDev;
        const wiki = await backend.wiki.createWiki(wsId, {
          title: 'Print Handbook',
          visibility: 'open',
        });
        const created = await backend.wiki.createPage(wiki.id, { title: 'Architecture Guide' });
        await backend.wiki.patchPage(wiki.id, created.id, { body, readAt: created.updatedAt });
        return { wikiId: wiki.id, pageId: created.id };
      },
      { wsId: WORKSPACE, body: richLongBody(marker) },
    );

    await goInside(page, wikiPath(target.wikiId, target.pageId));
    await expect(wikiScreen(page)).toBeVisible();
    const endLine = page.getByText(marker, { exact: true });
    await expect(endLine).toBeAttached();

    const screenOverflow = await wikiScreen(page)
      .locator('> div')
      .last()
      .evaluate((el) => getComputedStyle(el).overflowY);
    expect(screenOverflow).toBe('auto');

    await page.emulateMedia({ media: 'print' });

    await expectShellChromeHidden(page);
    expect(await displayOf(page, '[data-testid="page-tree-panel"]')).toEqual(['none']);
    await expectPaperColorsAndBreaks(page, endLine);
  });

  test('prints a course unit cleanly in dark mode without chrome or scroll clipping', async ({
    page,
  }) => {
    await startInDarkMode(page);
    await openApp(page);
    await expectDarkOnScreen(page);

    const marker = 'PRINT-END-COURSE-SENTINEL';
    const target = await page.evaluate(
      async ({ wsId, body }) => {
        const { backend } = (window as unknown as { fvociDev: PrintDev }).fvociDev;
        const course = await backend.course.createCourse(wsId, {
          title: 'Systems Course',
          visibility: 'open',
        });
        const unit = await backend.course.createUnit(course.id, {
          title: 'Unit 1: Memory Hierarchy',
          kind: 'unit',
        });
        await backend.course.patchUnit(course.id, unit.id, { body, readAt: unit.updatedAt });
        return { courseId: course.id, unitId: unit.id };
      },
      { wsId: WORKSPACE, body: richLongBody(marker) },
    );

    await goInside(page, `/w/${WORKSPACE}/courses/${target.courseId}/${target.unitId}`);
    const courseScreen = page.getByTestId('course-screen');
    await expect(courseScreen).toBeVisible();
    const endLine = page.getByText(marker, { exact: true });
    await expect(endLine).toBeAttached();

    const screenOverflow = await courseScreen
      .locator('> div')
      .last()
      .evaluate((el) => getComputedStyle(el).overflowY);
    expect(screenOverflow).toBe('auto');

    await page.emulateMedia({ media: 'print' });

    await expectShellChromeHidden(page);
    expect(await displayOf(page, '[data-testid="unit-tree-panel"]')).toEqual(['none']);
    await expectPaperColorsAndBreaks(page, endLine);
  });

  test('prints only the open card dialog in dark mode without the board behind it', async ({
    page,
  }) => {
    await startInDarkMode(page);
    await openApp(page);
    await expectDarkOnScreen(page);

    const marker = 'PRINT-END-CARD-SENTINEL';
    const ids = await page.evaluate(
      async ({ wsId, body }) => {
        const { backend } = (window as unknown as { fvociDev: PrintDev }).fvociDev;
        const boards = await backend.boards(wsId);
        const board = boards.find((item) => item.title === 'Project schedule');
        if (!board) throw new Error('missing Project schedule board');
        const [view] = await backend.views(board.id);
        if (!view) throw new Error('missing board view');
        const card = await backend.createCard(board.id, {
          title: 'Printable Specification Card',
          body,
        });
        return { boardId: board.id, viewId: view.id, cardId: card.id };
      },
      { wsId: WORKSPACE, body: richLongBody(marker) },
    );

    await goInside(page, boardPath(ids.boardId, ids.viewId, ids.cardId));
    const dialog = page.getByTestId('card-dialog');
    await expect(dialog).toBeVisible();
    const endLine = dialog.getByText(marker, { exact: true });
    await expect(endLine).toBeAttached();

    const screenScroll = await page
      .getByTestId('card-scroll')
      .evaluate((el) => getComputedStyle(el).overflowY);
    expect(screenScroll).toBe('auto');

    await page.emulateMedia({ media: 'print' });

    await expectShellChromeHidden(page);
    const isolation = await page.evaluate(() => {
      const app = document.getElementById('app');
      const cardDialog = document.querySelector<HTMLElement>('[data-testid="card-dialog"]');
      const overlay = document.querySelector<HTMLElement>('[data-slot="dialog-overlay"]');
      const closeBtn = document.querySelector<HTMLElement>('[data-testid="card-close"]');
      const propRow = document.querySelector<HTMLElement>('[data-property]');
      const chip = document.querySelector<HTMLElement>('[data-slot="option-chip"]');
      const cardStyle = cardDialog ? getComputedStyle(cardDialog) : null;
      const propStyle = propRow ? getComputedStyle(propRow) : null;
      const chipStyle = chip ? getComputedStyle(chip) : null;
      return {
        appDisplay: app ? getComputedStyle(app).display : '',
        overlayDisplay: overlay ? getComputedStyle(overlay).display : 'none',
        closeDisplay: closeBtn ? getComputedStyle(closeBtn).display : 'none',
        dialogDisplay: cardStyle?.display ?? '',
        dialogPosition: cardStyle?.position ?? '',
        dialogBg: cardStyle?.backgroundColor ?? '',
        dialogColor: cardStyle?.color ?? '',
        propBreakInside:
          propStyle?.getPropertyValue('break-inside').trim() ||
          propStyle?.getPropertyValue('page-break-inside').trim() ||
          '',
        chipPrintAdjust: chip
          ? chipStyle?.getPropertyValue('print-color-adjust').trim() ||
            chipStyle?.getPropertyValue('-webkit-print-color-adjust').trim() ||
            ''
          : 'exact',
      };
    });
    expect(isolation).toEqual({
      appDisplay: 'none',
      overlayDisplay: 'none',
      closeDisplay: 'none',
      dialogDisplay: 'block',
      dialogPosition: 'static',
      dialogBg: 'rgb(255, 255, 255)',
      dialogColor: 'rgb(17, 17, 17)',
      propBreakInside: 'avoid',
      chipPrintAdjust: 'exact',
    });
    await expectPaperColorsAndBreaks(page, endLine);
  });

  test('prints a diary page cleanly in dark mode and expands folded past-year entries', async ({
    page,
  }) => {
    await startInDarkMode(page);
    await openDiary(page, MORNING);
    await expectDarkOnScreen(page);

    const todayMarker = 'PRINT-END-DIARY-TODAY';
    const pastMarker = 'PRINT-END-DIARY-PAST-YEAR';
    const { diaryId } = await page.evaluate(() => {
      const match = /\/diaries\/([0-9a-f-]{36})\//u.exec(window.location.pathname);
      return { diaryId: match?.[1] ?? '' };
    });

    await page.evaluate(
      async ({ id, todayBody, pastBody }) => {
        const { backend } = (window as unknown as { fvociDev: PrintDev }).fvociDev;
        const todayEntry = await backend.diary.createEntry(id, '2026-11-21');
        await backend.diary.patchEntry(id, todayEntry.id, {
          body: todayBody,
          readAt: todayEntry.updatedAt,
          mood: 'great',
          weather: 'Clear sky',
        });
        const pastEntry = await backend.diary.createEntry(id, '2025-11-21');
        await backend.diary.patchEntry(id, pastEntry.id, {
          body: pastBody,
          readAt: pastEntry.updatedAt,
        });
      },
      {
        id: diaryId,
        todayBody: richLongBody(todayMarker),
        pastBody: richLongBody(pastMarker),
      },
    );

    const endToday = diaryPage(page).getByText(todayMarker, { exact: true });
    const endPast = year(page, '2025-11-21').getByText(pastMarker, { exact: true });
    await expect(endToday).toBeAttached();
    await expect(endPast).toBeAttached();

    const previewBefore = await year(page, '2025-11-21')
      .getByTestId('entry-preview')
      .evaluate((el) => ({
        overflowY: getComputedStyle(el).overflowY,
        maxHeight: getComputedStyle(el).maxHeight,
      }));
    expect(previewBefore.overflowY).toBe('hidden');
    expect(previewBefore.maxHeight).not.toBe('none');

    await page.emulateMedia({ media: 'print' });

    await expectShellChromeHidden(page);
    for (const navId of ['diary-previous', 'diary-today', 'diary-next', 'diary-pick']) {
      expect(await displayOf(page, `[data-testid="${navId}"]`)).toEqual(['none']);
    }

    const diaryChecks = await year(page, '2025-11-21').evaluate((cell) => {
      const cellStyle = getComputedStyle(cell);
      const preview = cell.querySelector<HTMLElement>('[data-testid="entry-preview"]');
      const previewStyle = preview ? getComputedStyle(preview) : null;
      return {
        yearBreakInside:
          cellStyle.getPropertyValue('break-inside').trim() ||
          cellStyle.getPropertyValue('page-break-inside').trim(),
        previewOverflowY: previewStyle?.overflowY ?? '',
        previewMaxHeight: previewStyle?.maxHeight ?? '',
      };
    });
    expect(diaryChecks).toEqual({
      yearBreakInside: 'avoid',
      previewOverflowY: 'visible',
      previewMaxHeight: 'none',
    });

    await expectPaperColorsAndBreaks(page, endToday);
    await expectPaperColorsAndBreaks(page, endPast);
  });
});
