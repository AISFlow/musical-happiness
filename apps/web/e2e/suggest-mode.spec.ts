/**
 * Suggest mode tracks what is written in a body; a cover and an icon are no part of one.
 * While a card's or a page's body is suggested in, no change of its icon or cover is
 * offered, and the reader is told to switch to Edit for it; back in Edit, it is offered
 * again.
 */
import { expect, test, type Page } from '@playwright/test';

import { boardPath } from './address.ts';
import { openApp } from './shell.support.ts';
import { nameThePage, newWiki, ON_A_PAGE } from './wiki.support.ts';

/** Every control that changes an icon or a cover, of a card or of a page. */
const CHANGES = [
  'button[data-testid="card-icon"]',
  '[data-testid="card-add-icon"]',
  'button[data-testid="page-icon"]',
  '[data-testid="page-add-icon"]',
  '[data-testid="banner-add-cover"]',
  '[data-testid="banner-change-cover"]',
  '[data-testid="banner-remove-cover"]',
].join(', ');

interface DevBackend {
  workspaces(): Promise<{ id: string }[]>;
  boards(workspaceId: string): Promise<{ id: string; title: string }[]>;
  views(boardId: string): Promise<{ id: string }[]>;
  cards(boardId: string): Promise<{ id: string; title: string }[]>;
}

/** Switches the body's review to `mode`, and waits until it says so. */
async function review(page: Page, mode: 'edit' | 'suggest'): Promise<void> {
  const pressed = page.getByTestId(`review-mode-${mode}`);
  await pressed.click();
  await expect(pressed).toHaveAttribute('aria-pressed', 'true');
}

test('a card offers no icon change while its body is suggested in', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByTestId('board-page')).toBeVisible();
  const address = await page.evaluate(async () => {
    const { backend } = (window as unknown as { fvociDev: { backend: DevBackend } }).fvociDev;
    const [workspace] = await backend.workspaces();
    const boards = await backend.boards(workspace?.id ?? '');
    const board = boards.find((each) => each.title.startsWith('Project schedule'));
    if (!board) throw new Error('the board');
    const [view] = await backend.views(board.id);
    const card = (await backend.cards(board.id)).find(
      (each) => each.title === 'Agree on the scope',
    );
    if (!card) throw new Error('the card');
    return [board.id, view?.id ?? '', card.id] as const;
  });
  await page.goto(boardPath(...address));
  await expect(page.getByTestId('card-body')).toHaveAttribute('data-editor', 'ready');
  const changes = page.locator(CHANGES);
  await expect(changes).not.toHaveCount(0);

  await review(page, 'suggest');
  await expect(changes).toHaveCount(0);
  await expect(page.getByTestId('appearance-suggesting-note')).toBeVisible();
  await review(page, 'edit');
  await expect(changes).not.toHaveCount(0);
  await expect(page.getByTestId('appearance-suggesting-note')).toHaveCount(0);
});

test('a page offers no icon or cover change while its body is suggested in', async ({ page }) => {
  await openApp(page);
  await newWiki(page, 'Handbook');
  await page.getByTestId('wiki-first-page').click();
  await expect(page).toHaveURL(ON_A_PAGE);
  await nameThePage(page, 'Welcome');
  const changes = page.locator(CHANGES);
  await expect(page.getByTestId('page-add-icon')).toBeAttached();
  await expect(page.getByTestId('banner-add-cover')).toBeAttached();

  await review(page, 'suggest');
  await expect(changes).toHaveCount(0);
  await expect(page.getByTestId('appearance-suggesting-note')).toBeVisible();
  await review(page, 'edit');
  await expect(page.getByTestId('page-add-icon')).toBeAttached();
  await expect(page.getByTestId('banner-add-cover')).toBeAttached();
});
