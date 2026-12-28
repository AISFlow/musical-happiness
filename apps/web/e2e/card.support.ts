/**
 * What the browser tests of an open card share: opening one by its address, its parts, and
 * what the in-memory backend stored of it.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import type { DocNode } from '../src/lib/editor/schema.ts';
import type { MemoryBackend } from '../src/lib/state/memory/backend.ts';

import { boardPath } from './address.ts';
import { documentBoundary } from './keyboard.support.ts';
import { atRest, chooseFromMenu, dev, nextFrame, type Stage } from './shell.support.ts';

export interface Place {
  boardId: string;
  viewId: string;
  cardId: string;
}

export const paragraph = (text: string): DocNode => ({
  type: 'doc',
  content: [{ type: 'paragraph', content: [{ type: 'text', text }] }],
});

export const cardPath = (place: Place): string =>
  boardPath(place.boardId, place.viewId, place.cardId);

/** The identifiers of a board, its first view and one of its cards, by their titles. */
export async function find(page: Page, board: string, card: string): Promise<Place> {
  await page.goto('/');
  // The whole app is read here for the first time, as in openApp.
  await expect(page.getByTestId('board-page')).toBeVisible({ timeout: 20_000 });
  return (await dev(page)).evaluate(
    async ({ backend }, [boardTitle, cardTitle]) => {
      const [workspace] = await backend.workspaces();
      const boards = await backend.boards(workspace?.id ?? '');
      const found = boards.find((each) => each.title.startsWith(boardTitle ?? ''));
      if (!found) throw new Error(`no board ${boardTitle}`);
      const views = await backend.views(found.id);
      const cards = await backend.cards(found.id);
      const wanted = cards.find((each) => each.title === cardTitle);
      if (!wanted) throw new Error(`no card ${cardTitle}`);
      const first =
        views.find((each) => each.title === 'Status board') ??
        [...views].sort((a, b) => a.title.localeCompare(b.title))[0];
      return { boardId: found.id, viewId: first?.id ?? '', cardId: wanted.id };
    },
    [board, card],
  );
}

/** Opens a card by its address and waits until its body, attachments and comments are there. */
export async function openCard(page: Page, board: string, card: string): Promise<Place> {
  const place = await find(page, board, card);
  await page.goto(cardPath(place));
  await expect(page.getByTestId('card-dialog')).toBeVisible();
  await expect(page.getByTestId('card-comments')).toBeVisible();
  return place;
}

/** A card to try everything on: a body, comments, and seven properties of different kinds, enough to scroll. */
export const openTaskCard = (page: Page): Promise<Place> =>
  openCard(page, 'Project schedule', 'Agree on the scope');

export const dialog = (page: Page): Locator => page.getByTestId('card-dialog');
export const scroller = (page: Page): Locator => page.getByTestId('card-scroll');
export const commentField = (page: Page): Locator => page.getByTestId('comment-field');
export const saveState = (page: Page): Locator => page.getByTestId('card-save-state');
export const cardTitle = (page: Page): Locator => page.getByTestId('card-title');
export const comments = (page: Page): Locator =>
  page.getByTestId('card-comments').locator('[data-comment]');
/** The way out of the card at its stage: an arrow on a full screen, a button elsewhere. */
export const wayOut = (page: Page): Locator =>
  page.getByTestId(stageHere() === 'compact' ? 'card-back' : 'card-close');

/**
 * Waits until what a card draws late is there: the editor of its body with the line under it, and
 * the comments. Each pushes what is below it down, "Attach" and "Sub-cards" among it, and a press
 * on what is pushed away meanwhile gives it the focus and no click.
 */
export async function cardStands(page: Page): Promise<Locator> {
  const frame = dialog(page);
  await expect(frame).toBeVisible({ timeout: 20_000 });
  const body = frame.getByTestId('card-body');
  await expect(body).toHaveAttribute('data-editor', 'ready', { timeout: 20_000 });
  await expect(body.getByTestId('doc-info')).toBeVisible();
  await expect(frame.getByTestId('card-comments')).toBeVisible();
  await atRest(frame);
  return frame;
}

/** The editor of the body, once the piece of the app that holds it has arrived. */
export async function bodyEditor(page: Page): Promise<Locator> {
  await expect(page.getByTestId('card-body')).toHaveAttribute('data-editor', 'ready');
  return page.getByTestId('card-body').locator('[contenteditable]').first();
}

/** The line of a property, by the name of the property. */
export function property(page: Page, name: string): Locator {
  return dialog(page)
    .locator('[data-property]')
    .filter({ has: page.locator('dt', { hasText: new RegExp(`^\\s*${name}\\s*$`) }) });
}

/** Chooses a line of the card's menu. */
export async function cardMenu(page: Page, action: string): Promise<void> {
  await chooseFromMenu(page, page.getByTestId('card-menu'), action);
}

/** Makes the in-memory backend take this long to answer, in milliseconds. */
export async function setLatency(page: Page, latency: number): Promise<void> {
  await (
    await dev(page)
  ).evaluate(({ backend }, wanted) => {
    backend.latency = wanted;
  }, latency);
}

/** Types at one end of the body. */
export async function typeAt(editor: Locator, end: 'start' | 'end', text: string): Promise<void> {
  await editor.click();
  await documentBoundary(editor.page(), end);
  await editor.page().keyboard.type(text);
}

/** Closes the picker that is open: a sheet has a button for it, a popover takes Escape. */
export async function closePicker(page: Page): Promise<void> {
  // Only the sheet that is open: one that was just closed is still on its way out.
  const sheet = page.locator('[data-testid="bottom-sheet"][data-state="open"]');
  if ((await sheet.count()) > 0)
    await sheet.last().getByRole('button', { name: 'Done', exact: true }).click();
  else await page.keyboard.press('Escape');
  await expect(sheet).toHaveCount(0);
}

/**
 * Lets the page lay itself out again after a test changed a style by hand.
 * A measurement taken right after such a change can still be the old one, and one
 * taken while the card still opens is where the card is on its way.
 */
export async function laidOut(page: Page): Promise<void> {
  await atRest(page.getByTestId('comment-composer'));
  await nextFrame(page);
  await nextFrame(page);
}

/** The stored card, as the backend has it. */
export const stored = async (page: Page, place: Place): ReturnType<MemoryBackend['card']> =>
  (await dev(page)).evaluate(
    ({ backend }, { boardId, cardId }) => backend.card(boardId, cardId),
    place,
  );

/** The plain text of a stored body. */
export function textOf(body: unknown): string {
  const node = (body ?? {}) as { text?: string; content?: unknown[] };
  return (node.text ?? '') + (node.content ?? []).map(textOf).join('');
}
/** Waits until the stored body has this text in it. */
export const keepsText = (page: Page, place: Place, text: string): Promise<void> =>
  expect.poll(async () => textOf((await stored(page, place)).body)).toContain(text);

export const STAGES: Record<string, Stage> = {
  mobile: 'compact',
  middle: 'medium',
  desktop: 'expanded',
};
/** The stage of the project that runs. */
export const stageHere = (): Stage => STAGES[test.info().project.name] ?? 'expanded';
export const FRAME_OF_STAGE: Record<Stage, string> = {
  compact: 'full',
  medium: 'panel',
  expanded: 'dialog',
};
