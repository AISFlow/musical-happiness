/**
 * The body of a card, end to end, on the in-memory backend: sent as it is
 * typed, edited together with another tab, and what is said when it was
 * written anew elsewhere; with the pictures of the card, one of which shows that.
 * At the three stages, as `card.spec.ts`, which has the rest of the card.
 *
 * `FVOCI_SCREENS=1` takes the pictures, into `target/screens/card/`
 * (`e2e/screens.ts`).
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import type { DocNode } from '../src/lib/editor/schema.ts';

import {
  type Place,
  bodyEditor,
  cardPath,
  cardTitle,
  closePicker,
  commentField,
  dialog,
  keepsText,
  openTaskCard,
  paragraph,
  property,
  saveState,
  scroller,
  setLatency,
  stored,
  textOf,
  typeAt,
  wayOut,
} from './card.support.ts';
import { camera } from './screens.ts';
import { scrollTo } from './scroll.support.ts';
import { dev } from './shell.support.ts';

// The longer tests here take a dozen steps each. On a machine that is busy with
// other work they have run past the default of thirty seconds without anything
// being wrong, so every test of this file gets three times that.
test.describe.configure({ mode: 'parallel', timeout: 90_000 });

test('the body is sent as it is typed, and is there when the card is opened again', async ({
  page,
}) => {
  const place = await openTaskCard(page);
  const editor = await bodyEditor(page);
  await expect(saveState(page)).toHaveText('');

  await typeAt(editor, 'start', 'Typed and kept. ');
  await expect(saveState(page)).toHaveText('Saving…');
  await expect(saveState(page)).toHaveText('Saved');
  // The card's body is written from the room's document a little later.
  await keepsText(page, place, 'Typed and kept');

  // Closing sends what the pause has not sent yet.
  await page.keyboard.type('And this too. ');
  await wayOut(page).click();
  await expect(dialog(page)).toBeHidden();
  await keepsText(page, place, 'And this too');

  await page.locator(`[data-card="${place.cardId}"]`).click();
  await expect(await bodyEditor(page)).toContainText('Typed and kept. And this too.');
});

test('two tabs edit one body together: each sees what the other types, and both stay', async ({
  page,
  context,
}) => {
  const place = await openTaskCard(page);
  const editor = await bodyEditor(page);
  const other = await context.newPage();
  await other.goto(cardPath(place));
  const theirs = await bodyEditor(other);

  await typeAt(editor, 'start', 'From the first tab. ');
  await typeAt(theirs, 'end', ' From the second tab.');

  for (const shown of [editor, theirs]) {
    await expect(shown).toContainText('From the first tab. ');
    await expect(shown).toContainText(' From the second tab.');
  }
  await expect(saveState(page)).toHaveText('Saved');
  await expect(saveState(other)).toHaveText('Saved');
  expect(await theirs.textContent()).toBe(await editor.textContent());
  await other.close();
});

test('a body written whole elsewhere while the reader types: the new text shows, and what was lost is said', async ({
  page,
}) => {
  const place = await openTaskCard(page);
  const editor = await bodyEditor(page);
  await replacedWhileTyping(page, place, editor);
  const notice = page.getByTestId('body-lost');
  await expect(notice).toContainText('replaced elsewhere');
  await expect(await bodyEditor(page)).toHaveText('Theirs');
  await notice.getByRole('button', { name: 'Close' }).click();
  await expect(notice).toHaveCount(0);

  // The editor takes typing again, and it is kept.
  await typeAt(await bodyEditor(page), 'end', ' and mine after');
  await expect(saveState(page)).toHaveText('Saved');
  await expect
    .poll(async () => textOf((await stored(page, place)).body))
    .toBe('Theirs and mine after');
});

test('somebody else changes only a property while the reader writes: both are kept, without a notice', async ({
  page,
}) => {
  const place = await openTaskCard(page);
  const editor = await bodyEditor(page);
  await setLatency(page, 1000);
  await typeAt(editor, 'start', 'Written meanwhile. ');
  const handle = await dev(page);
  await handle.evaluate(async ({ someoneElse }, { boardId, cardId }) => {
    await someoneElse().patchCard(boardId, cardId, { title: 'Renamed by them' });
  }, place);

  await expect(saveState(page)).toHaveText('Saved', { timeout: 15_000 });
  await expect(page.getByTestId('body-lost')).toHaveCount(0);
  await expect(cardTitle(page)).toHaveValue('Renamed by them');
  await keepsText(page, place, 'Written meanwhile');
  expect((await stored(page, place)).title).toBe('Renamed by them');
});

test('the reader stays in the body when the room sends it anew, with the caret where it was', async ({
  page,
}) => {
  const place = await openTaskCard(page);
  const editor = await bodyEditor(page);
  await typeAt(editor, 'start', 'Mine ');
  // In the card already: what follows loses nothing.
  await keepsText(page, place, 'Mine ');
  await otherJoins(page, place);
  await writtenWholeElsewhere(page, place, paragraph('Theirs, written whole'));
  await expect(await bodyEditor(page)).toHaveText('Theirs, written whole');
  await expect(page.getByTestId('body-lost')).toHaveCount(0);
  // Not pressed again: the new editor has the focus, and the caret near where it was.
  await page.keyboard.type('Z');
  await expect(await bodyEditor(page)).toContainText('Z');
  // Where it was in the line (after "Mine "), not at the start the new editor begins with.
  expect((await (await bodyEditor(page)).textContent())?.startsWith('Z')).toBe(false);
  expect(await page.evaluate(() => document.activeElement?.closest('.ProseMirror') !== null)).toBe(
    true,
  );
});

/**
 * Somebody else becomes a member of the card's board: a card is read by its
 * board's members only. Done before anything is slowed down, so that their
 * write then takes no longer than the write itself.
 */
async function otherJoins(page: Page, place: Place): Promise<void> {
  const handle = await dev(page);
  await handle.evaluate(async ({ backend, someoneElse }, boardId) => {
    await backend.addMember(boardId, (await someoneElse().me()).id, 'editor');
  }, place.boardId);
}

/** Somebody else, a member (`otherJoins`), writes the card's body whole as another client of the API does. */
async function writtenWholeElsewhere(page: Page, place: Place, body: DocNode): Promise<void> {
  const handle = await dev(page);
  await handle.evaluate(
    async ({ someoneElse }, { boardId, cardId, written }) => {
      const other = someoneElse();
      const { updatedAt } = await other.card(boardId, cardId);
      await other.writeCardBody(boardId, cardId, { body: written, readAt: updatedAt });
    },
    { ...place, written: body },
  );
}

/**
 * The reader types, and before that reaches the room somebody else writes
 * the body whole (as a client of the server's API does): the room gets a new
 * document and the reader's typing is dropped with the old one. The reader's
 * backend is slowed down for the moment, so that the other write comes first.
 */
async function replacedWhileTyping(page: Page, place: Place, editor: Locator): Promise<void> {
  await otherJoins(page, place);
  await setLatency(page, 1500);
  await typeAt(editor, 'start', 'Mine. ');
  await writtenWholeElsewhere(page, place, paragraph('Theirs'));
  await expect(page.getByTestId('body-lost')).toBeVisible({ timeout: 15_000 });
  await setLatency(page, 40);
}

test.describe('pictures of the card', () => {
  test.skip(!process.env.FVOCI_SCREENS, 'set FVOCI_SCREENS=1 to take the pictures');

  for (const scheme of ['light', 'dark'] as const) {
    test(`the card, its menu, a picker and a loss of typing (${scheme})`, async ({ page }) => {
      const shoot = await camera(page, 'card', scheme);
      const place = await openTaskCard(page);
      const editor = await bodyEditor(page);
      await shoot('card');

      // Further down: attachments, uploads and comments.
      const file = { name: 'kick-off-notes.txt', mimeType: 'text/plain' };
      await page
        .getByTestId('attach-input')
        .setInputFiles([{ ...file, buffer: Buffer.alloc(2300, 'x') }]);
      const attached = page.getByTestId('card-attachments').locator('[data-attachment]');
      await expect(attached).toHaveCount(1);
      await commentField(page).fill('다음 주 화요일까지 초안을 올릴게요.');
      await page.getByTestId('comment-send').click();
      await commentField(page).fill('A comment that is being written');
      await page.getByTestId('card-comments').scrollIntoViewIfNeeded();
      await shoot('card-comments');

      // The select picker of a property: a sheet on a compact page, a popover otherwise.
      await scrollTo(scroller(page), 0, 0);
      await property(page, 'Status').locator('[data-slot="property-select"]').click();
      await expect(page.getByRole('option').first()).toBeVisible();
      await shoot('card-select');
      await closePicker(page);

      // The menu of a property's definition.
      await property(page, 'Phase').getByTestId('property-name').click();
      await expect(page.getByTestId('property-menu')).toBeVisible();
      await shoot('card-property-menu');
      await closePicker(page);

      // The card's own menu.
      await page.getByTestId('card-menu').click();
      await expect(page.locator('[data-action="copy-link"]')).toBeVisible();
      await shoot('card-menu');
      await closePicker(page);

      // What the reader typed was dropped with a body written whole elsewhere.
      await replacedWhileTyping(page, place, editor);
      await page.getByTestId('body-lost').scrollIntoViewIfNeeded();
      await shoot('card-body-lost');
    });
  }
});
