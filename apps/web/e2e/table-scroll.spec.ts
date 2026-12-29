/**
 * Where the table is scrolled to: kept as the window changes size, across the
 * stages and back, and how scrolling goes in a table of five hundred rows. What
 * the table shows and how it is edited is in `table.spec.ts`.
 */
import { expect, test } from '@playwright/test';

import { boardPath } from './address.ts';
import { seenResized } from './kanban.support.ts';
import { scrollTo } from './scroll.support.ts';
import { type Dev } from './shell.support.ts';
import {
  CUSTOMERS,
  SCHEDULE,
  addCards,
  cardRows,
  cellOf,
  columnId,
  openView,
  press,
  roomOf,
  rowId,
  scrolledTo,
  table,
} from './table.support.ts';

test.describe('when the window changes size', () => {
  test('the place the table is scrolled to stays, across the three stages and back', async ({
    page,
  }) => {
    const opened = await openView(page, ...CUSTOMERS);
    await addCards(page, opened, 60);
    await expect(cardRows(page)).toHaveCount(65);
    const start = page.viewportSize() ?? { width: 1280, height: 720 };
    const scroller = await table(page).elementHandle();
    const place = { x: 180, y: 420 };
    await scrollTo(table(page), place.x, place.y);
    await scrolledTo(page, place);

    // Compact, medium, expanded, turned on its side, and back to where it began.
    for (const size of [
      { width: 412, height: 839 },
      { width: 626, height: 890 },
      { width: 890, height: 626 },
      { width: 1280, height: 720 },
      { width: 626, height: 890 },
      start,
    ]) {
      await page.setViewportSize(size);
      await scrolledTo(page, place, `${size.width}×${size.height}`);
    }
    // The same element all along: nothing was drawn anew.
    expect(await table(page).evaluate((element, before) => element === before, scroller)).toBe(
      true,
    );
  });

  test('a place the wider window cannot hold comes back when the window narrows again', async ({
    page,
  }) => {
    const opened = await openView(page, ...SCHEDULE);
    await addCards(page, opened, 30);
    await page.setViewportSize({ width: 900, height: 500 });
    await expect(cardRows(page)).toHaveCount(36);
    const room = await roomOf(page);
    expect(room.x).toBeGreaterThan(150);
    expect(room.y).toBeGreaterThan(200);
    const place = { x: Math.min(300, room.x), y: 200 };
    await scrollTo(table(page), place.x, place.y);
    await scrolledTo(page, place);

    // A window changes size in a frame of its own, in which the page's observers are told of
    // it. A size the test sets and reads at once is laid out between two frames: the place is
    // cut where no observer sees it, and a window narrowed again before the next frame was
    // never wide to them.
    const resize = (width: number, height: number): Promise<void> =>
      seenResized(table(page), () => page.setViewportSize({ width, height }));

    // In a window this large the whole table fits, under the header and the row of quick
    // filters: there is nothing to scroll.
    await resize(2400, 2200);
    await scrolledTo(page, { x: 0, y: 0 });
    await resize(900, 500);
    await scrolledTo(page, place);

    // What the reader scrolls to in the large window is theirs: it is not undone later.
    await resize(1400, 500);
    await scrollTo(table(page), 0, 40);
    await scrolledTo(page, { x: 0, y: 40 });
    await resize(900, 500);
    await scrolledTo(page, { x: 0, y: 40 });
  });

  test('a window turned on its side and back keeps the sideways place', async ({ page }) => {
    // The sizes at which a device lost the place, with the page's own observers
    // in their own order: the stage changes with the turn, and the table's pane
    // with it.
    const opened = await openView(page, ...SCHEDULE);
    await addCards(page, opened, 5);
    const turn = async (width: number, height: number, stage: string): Promise<void> => {
      await page.setViewportSize({ width, height });
      await expect(page.locator('[data-stage]').first()).toHaveAttribute('data-stage', stage);
    };
    await turn(626, 890, 'medium');
    await scrollTo(table(page), 100, 0);
    await scrolledTo(page, { x: 100 });
    await turn(890, 626, 'expanded');
    expect((await roomOf(page)).x).toBeGreaterThanOrEqual(100);
    await scrolledTo(page, { x: 100 });
    await turn(626, 890, 'medium');
    await scrolledTo(page, { x: 100 });
  });

  test('only WebKit is told to leave the table where it is when something above grows', async ({
    page,
    browserName,
  }) => {
    await openView(page, 'Project schedule', 'Task table');
    // Its scroll anchoring moves the table a pixel and back after a resize (styles/app.css,
    // `webkit:`); the other engines keep theirs, and with it what is read in place.
    expect(await table(page).evaluate((element) => getComputedStyle(element).overflowAnchor)).toBe(
      browserName === 'webkit' ? 'none' : 'auto',
    );
  });

  test('a layout that is one beat late does not cost the sideways place', async ({ page }) => {
    // What a device did: the window widens, the pane is laid
    // out once at the width the old stage gives it (wide enough to cut the
    // scroll position), and only then a script narrows it to its real width.
    const opened = await openView(page, ...SCHEDULE);
    await addCards(page, opened, 5);
    await page.setViewportSize({ width: 900, height: 600 });
    expect((await roomOf(page)).x).toBeGreaterThan(150);
    await scrollTo(table(page), 120, 0);
    await scrolledTo(page, { x: 120 });

    const cut = await table(page).evaluate(
      (element) =>
        new Promise<number>((resolve) => {
          const pane = element.closest<HTMLElement>('main') ?? element.parentElement;
          if (!pane) throw new Error('the table has no pane');
          let seen = -1;
          // As the page's own observer does: it sees the wide box after the
          // layout, and narrows it in answer.
          const observer = new ResizeObserver(() => {
            if (seen !== -1) return;
            seen = element.scrollLeft;
            pane.style.flex = '';
            pane.style.width = '';
            observer.disconnect();
            resolve(seen);
          });
          pane.style.flex = 'none';
          pane.style.width = '3000px';
          observer.observe(pane);
        }),
    );
    // The browser did cut the position in the layout in between.
    expect(cut).toBeLessThan(120);
    await scrolledTo(page, { x: 120 });
  });

  test('a field being typed in keeps its text and the caret', async ({ page }) => {
    await openView(page, ...CUSTOMERS);
    const start = page.viewportSize() ?? { width: 1280, height: 720 };
    const id = await rowId(page, 'Customer A');
    const contact = cellOf(page, id, await columnId(page, 'Contact name'));
    await press(contact);
    const field = contact.locator('input');
    await field.fill('Half typ');
    for (const size of [{ width: 412, height: 839 }, { width: 890, height: 626 }, start]) {
      await page.setViewportSize(size);
      await expect(field).toBeFocused();
    }
    await page.keyboard.type('ed');
    await expect(field).toHaveValue('Half typed');
  });
});

test.describe('five hundred rows', () => {
  test.skip(!process.env.FVOCI_MEASURE, 'set FVOCI_MEASURE=1 to measure');
  // Run it with `--trace off --workers 1`: recording a trace takes a snapshot of the page at
  // every step, and that would be what is measured.

  test('how long the first drawing takes, and how scrolling goes', async ({ page }) => {
    test.setTimeout(120_000);
    await page.goto('/');
    await expect(page.getByTestId('app-shell')).toBeVisible();
    // The cards are made while another board is shown; then the table is opened on all of them at once.
    const target = await page.evaluate(async () => {
      const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
      const [workspace] = await backend.workspaces();
      const boards = await backend.boards(workspace?.id ?? '');
      const board = boards.find((each) => each.title === 'Customer contacts');
      const other = boards.find((each) => each.title === 'Meeting notes');
      if (!board || !other) throw new Error('the seed has no such boards');
      const view = (await backend.views(board.id)).find((each) => each.title === 'All customers');
      const start = (await backend.views(other.id)).find((each) => each.title === 'All meetings');
      if (!view || !start) throw new Error('the seed has no such views');
      backend.latency = 0;
      for (let at = 0; at < 495; at += 1) {
        await backend.createCard(board.id, { title: `Contact ${String(at + 1).padStart(3, '0')}` });
      }
      return { board: board.id, view: view.id, other: other.id, start: start.id };
    });
    const go = (path: string): Promise<void> =>
      page.evaluate((to) => {
        history.pushState(null, '', to);
        window.dispatchEvent(new PopStateEvent('popstate'));
      }, path);
    await go(boardPath(target.other, target.start));
    await expect(cardRows(page)).toHaveCount(4);

    const firstDraw = await page.evaluate(
      async (to) => {
        const started = performance.now();
        history.pushState(null, '', to);
        window.dispatchEvent(new PopStateEvent('popstate'));
        // The table draws a window of its rows (table-window.ts): it is drawn once it counts them all.
        const counted = (): number =>
          Number(document.querySelector('[data-testid="table"]')?.getAttribute('aria-rowcount'));
        while (!(counted() >= 503)) await new Promise((resolve) => setTimeout(resolve, 0));
        const drawn = performance.now();
        // Two frames: the rows are laid out and painted.
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        return { toRows: drawn - started, toPaint: performance.now() - started };
      },
      boardPath(target.board, target.view),
    );
    // The headings, 500 rows, the row that adds one and the totals.
    await expect(table(page)).toHaveAttribute('aria-rowcount', '503');

    const nodes = await table(page).evaluate((element) => element.querySelectorAll('*').length);
    const scroll = await table(page).evaluate(async (element) => {
      const frames: number[] = [];
      let last = performance.now();
      for (let at = 0; at < 120; at += 1) {
        element.scrollTop += 60;
        element.scrollLeft = (at % 40) * 10;
        await new Promise((resolve) => requestAnimationFrame(resolve));
        const now = performance.now();
        frames.push(now - last);
        last = now;
      }
      frames.sort((a, b) => a - b);
      return {
        median: frames[Math.floor(frames.length / 2)],
        p95: frames[Math.floor(frames.length * 0.95)],
        worst: frames.at(-1),
      };
    });
    // One cell edited among five hundred rows: one of those drawn, half way down them.
    const edit = await page.evaluate(async () => {
      const cells = document.querySelectorAll<HTMLElement>(
        '[data-testid="table"] [data-nav-row][data-card] [data-kind="value"]',
      );
      const cell = cells[Math.floor(cells.length / 2)];
      const started = performance.now();
      cell?.click();
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      return performance.now() - started;
    });
    const round = (value: number | undefined): number => Math.round((value ?? 0) * 10) / 10;
    // A figure for the report, not a check: printed where the test runner shows it.
    console.warn(
      `[${test.info().project.name}] 500 rows × 13 columns: ${nodes} elements; ` +
        `first drawing ${round(firstDraw.toRows)} ms to the rows, ${round(firstDraw.toPaint)} ms to the second frame after; ` +
        `scrolling 120 frames: median ${round(scroll.median)} ms, 95th ${round(scroll.p95)} ms, worst ${round(scroll.worst)} ms; ` +
        `pressing a cell: ${round(edit)} ms to the second frame after`,
    );
  });
});
