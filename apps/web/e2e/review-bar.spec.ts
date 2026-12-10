/**
 * The bar of a body's review (the Edit | Suggest switch and the count of what waits) is
 * seen without scrolling to the end of a long body, in a card as wide as the window or
 * in a dialog; and it is still after the body, which it does not push down. While the
 * body is typed in, the bar is over none of it.
 */
import { expect, test, type Page } from '@playwright/test';

import { boardPath } from './address.ts';

interface Place {
  boardId: string;
  viewId: string;
  cardId: string;
}

interface DevBackend {
  workspaces(): Promise<{ id: string }[]>;
  boards(workspaceId: string): Promise<{ id: string; title: string }[]>;
  views(boardId: string): Promise<{ id: string; title: string }[]>;
  cards(boardId: string): Promise<{ id: string; title: string }[]>;
}

/** A card of the welcome board, by the titles of both. */
async function cardOf(page: Page, board: string, card: string): Promise<Place> {
  await page.goto('/');
  await expect(page.getByTestId('board-page')).toBeVisible();
  return page.evaluate(
    async ([boardTitle, cardTitle]) => {
      const { backend } = (window as unknown as { fvociDev: { backend: DevBackend } }).fvociDev;
      const [workspace] = await backend.workspaces();
      const boards = await backend.boards(workspace?.id ?? '');
      const found = boards.find((each) => each.title.startsWith(boardTitle ?? ''));
      if (!found) throw new Error(`no board ${boardTitle}`);
      const [view] = await backend.views(found.id);
      const wanted = (await backend.cards(found.id)).find((each) => each.title === cardTitle);
      if (!wanted) throw new Error(`no card ${cardTitle}`);
      return { boardId: found.id, viewId: view?.id ?? '', cardId: wanted.id };
    },
    [board, card],
  );
}

for (const size of [
  { width: 390, height: 780 },
  { width: 1280, height: 720 },
]) {
  test(`at ${size.width} px the review bar is in sight above a long body's end`, async ({
    page,
  }) => {
    await page.setViewportSize(size);
    const place = await cardOf(page, 'Project schedule', 'Agree on the scope');
    await page.goto(boardPath(place.boardId, place.viewId, place.cardId));
    const body = page.getByTestId('card-body');
    await expect(body).toHaveAttribute('data-editor', 'ready');
    const bar = page.getByTestId('inline-review-bar');
    await expect(bar).toBeVisible();

    const editor = body.locator('[contenteditable]').first();
    await editor.click();
    for (let line = 0; line < 40; line += 1) {
      await page.keyboard.type(`line ${line}`);
      await page.keyboard.press('Enter');
    }
    await expect(editor).toContainText('line 39');
    // While the body is typed in, the bar is not over the lines being written: the editor
    // keeps its caret clear of the edge of the box, not of a bar over it.
    const covered = await page.evaluate(() => {
      const bar = document.querySelector('[data-testid="inline-review-bar"]');
      const body = document.querySelector('[data-testid="card-body"] [contenteditable]');
      const walk = body && document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
      let last: Element | null = null;
      while (walk?.nextNode()) {
        if (walk.currentNode.textContent?.includes('line 39'))
          last = walk.currentNode.parentElement;
      }
      if (!bar || !last) throw new Error('the bar and the last line');
      const [over, under] = [bar.getBoundingClientRect(), last.getBoundingClientRect()];
      return under.bottom > over.top && under.top < over.bottom;
    });
    expect(covered).toBe(false);
    // While the body is typed in on a touch screen, its keyboard bar holds the foot of
    // the box; the review bar is wanted by whoever is not typing.
    await editor.evaluate((element) => {
      (element as HTMLElement).blur();
    });
    await expect(page.getByTestId('mobile-editor-toolbar')).toHaveCount(0);

    const scroll = page.getByTestId('card-scroll');
    // The body's first line at the top of the box (or the box at its top, if the body
    // starts within it): the body runs past the foot of the box, and the bar is there.
    await scroll.evaluate((element) => {
      const editable = element.querySelector('[data-testid="card-body"] [contenteditable]');
      if (!editable) throw new Error('the body');
      element.scrollTop = 0;
      const below = editable.getBoundingClientRect().top - element.getBoundingClientRect().top;
      element.scrollTop = Math.max(0, below);
    });
    const seen = await scroll.evaluate((element) => {
      const box = element.getBoundingClientRect();
      const bar = element.querySelector('[data-testid="inline-review-bar"]');
      const editable = element.querySelector('[data-testid="card-body"] [contenteditable]');
      if (!bar || !editable) throw new Error('the bar and the body');
      const shown = bar.getBoundingClientRect();
      const x = shown.left + shown.width / 2;
      const y = shown.top + shown.height / 2;
      return {
        bodyRunsPast: editable.getBoundingClientRect().bottom > box.bottom,
        inBox: shown.top >= box.top && shown.bottom <= box.bottom + 1,
        onTop: bar.contains(document.elementFromPoint(x, y)),
        afterBody: Boolean(
          editable.compareDocumentPosition(bar) & Node.DOCUMENT_POSITION_FOLLOWING,
        ),
      };
    });
    expect(seen).toEqual({ bodyRunsPast: true, inBox: true, onTop: true, afterBody: true });

    // In Suggest mode the bar, which holds the mode's hint then, covers no more than a
    // sixth of the box where it is over the body.
    await page.getByTestId('review-mode-suggest').click();
    await expect(page.getByTestId('review-mode-suggest-hint')).toBeVisible();
    const suggesting = await scroll.evaluate((element) => {
      const box = element.getBoundingClientRect();
      const bar = element.querySelector('[data-testid="inline-review-bar"]');
      const editable = element.querySelector('[data-testid="card-body"] [contenteditable]');
      if (!bar || !editable) throw new Error('the bar and the body');
      const shown = bar.getBoundingClientRect();
      const over = shown.top < editable.getBoundingClientRect().bottom;
      return { over, tall: shown.height > box.height / 6 };
    });
    expect(suggesting.over && suggesting.tall).toBe(false);
  });
}
