/**
 * The comments and the attachments of an open card, end to end, on the
 * in-memory backend, at the three stages of the page.
 */
import { expect, test } from '@playwright/test';

import type { BackendError } from '../src/lib/state/backend.ts';

import {
  cardMenu,
  cardStands,
  commentField,
  comments,
  dialog,
  openTaskCard,
  paragraph,
  setLatency,
} from './card.support.ts';
import { primaryKey, primaryName } from './keyboard.support.ts';
import { dev } from './shell.support.ts';

// The longer tests here take a dozen steps each. On a machine that is busy with
// other work they have run past the default of thirty seconds without anything
// being wrong, so every test of this file gets three times that.
test.describe.configure({ mode: 'parallel', timeout: 90_000 });

test('comments: written with the button and with Ctrl+Enter, lines become paragraphs, and the own ones can be deleted', async ({
  page,
}) => {
  const place = await openTaskCard(page);
  const list = comments(page);
  const count = await list.count();
  expect(count).toBeGreaterThan(0);
  // The seeded ones are from the others on the board: no delete button on them.
  const send = page.getByTestId('comment-send');
  await expect(send).toBeDisabled();

  await commentField(page).fill('First line\n\nSecond line');
  await send.click();
  await expect(list).toHaveCount(count + 1);
  await expect(commentField(page)).toHaveValue('');
  const mine = list.last();
  await expect(mine.locator('p').filter({ hasText: 'First line' })).toHaveText('First line');
  await expect(mine.locator('p').filter({ hasText: 'Second line' })).toHaveText('Second line');
  await expect(mine).toContainText('김하나 (@hana)');
  const handle = await dev(page);
  const bodies = await handle.evaluate(
    async ({ backend }, { boardId, cardId }) =>
      (await backend.comments(boardId, cardId)).map((each) => each.body),
    place,
  );
  expect(bodies).toContainEqual({
    type: 'doc',
    content: [
      { type: 'paragraph', content: [{ type: 'text', text: 'First line' }] },
      { type: 'paragraph', content: [{ type: 'text', text: 'Second line' }] },
    ],
  });

  const modifier = await primaryName(page);
  await expect(commentField(page)).toHaveAttribute(
    'title',
    modifier === 'Meta' ? '⌘Enter sends' : 'Ctrl+Enter sends',
  );
  await expect(commentField(page)).toHaveAttribute('aria-keyshortcuts', `${modifier}+Enter`);
  await commentField(page).fill('The other modifier does not send');
  await commentField(page).press(`${modifier === 'Meta' ? 'Control' : 'Meta'}+Enter`);
  await expect(list).toHaveCount(count + 1);
  await expect(commentField(page)).not.toHaveValue('');
  await commentField(page).fill('With the keyboard');
  await commentField(page).press(await primaryKey(page, 'Enter'));
  await expect(list).toHaveCount(count + 2);
  await expect(list.last()).toContainText('With the keyboard');
  // Sent after the other modifier was pressed, and alone: that press sent nothing.
  await expect(list.filter({ hasText: 'The other modifier does not send' })).toHaveCount(0);
  // The newest comment is in sight.
  await expect(list.last()).toBeInViewport();

  await list.last().getByRole('button', { name: 'Delete the comment' }).click();
  await expect(list).toHaveCount(count + 1);
  await cardMenu(page, 'undo');
  await expect(list).toHaveCount(count + 2);
});

test('a comment changed twice says what each text changed from the one before, the first as it was', async ({
  page,
}) => {
  await openTaskCard(page);
  const list = comments(page);
  const count = await list.count();
  await commentField(page).fill('Buy milk today');
  await page.getByTestId('comment-send').click();
  await expect(list).toHaveCount(count + 1);
  const mine = list.last();
  for (const text of ['Buy oat milk today', 'Buy oat milk tomorrow']) {
    await mine.locator('[data-action="edit"]').click();
    const field = mine.getByRole('textbox', { name: 'Comment text' });
    await field.fill(text);
    await field.press(await primaryKey(page, 'Enter'));
    await expect(mine).toContainText(text);
  }
  await mine.locator('[data-action="history"]').click();
  const texts = mine.getByTestId('comment-history').locator('[data-version]');
  await expect(texts).toHaveCount(3);
  await expect(texts.nth(0)).toContainText('Buy milk today');
  await expect(texts.nth(0).locator('ins, del')).toHaveCount(0);
  await expect(texts.nth(1).locator('ins')).toHaveText(['oat ']);
  await expect(texts.nth(1).locator('del')).toHaveCount(0);
  await expect(texts.nth(1).getByTestId('comment-diff-counts')).toHaveText('1 added · 0 removed');
  await expect(texts.nth(2)).toHaveAttribute('data-version', 'now');
  await expect(texts.nth(2).locator('del')).toHaveText(['today']);
  await expect(texts.nth(2).locator('ins')).toHaveText(['tomorrow']);
  // Heard as well as seen: each mark says what it is.
  await expect(texts.nth(2).locator('ins')).toHaveAttribute('data-diff-label', 'Added');
});

test('a comment that is being written is not lost by leaving: Escape leaves the field first, and the draft waits for the card', async ({
  page,
}) => {
  const place = await openTaskCard(page);
  await commentField(page).fill('Not sent yet');
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeVisible();
  await expect(commentField(page)).not.toBeFocused();
  await expect(commentField(page)).toHaveValue('Not sent yet');

  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeHidden();
  await page.locator(`[data-card="${place.cardId}"]`).click();
  await expect(commentField(page)).toHaveValue('Not sent yet');

  // Sent, it is not a draft any more.
  await page.getByTestId('comment-send').click();
  await expect(commentField(page)).toHaveValue('');
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeHidden();
  await page.locator(`[data-card="${place.cardId}"]`).click();
  await expect(commentField(page)).toHaveValue('');
});

test('a comment somebody else writes appears by itself', async ({ page }) => {
  const place = await openTaskCard(page);
  const list = comments(page);
  const count = await list.count();
  const handle = await dev(page);
  await handle.evaluate(
    async ({ someoneElse }, { boardId, cardId, body }) => {
      await someoneElse().createComment(boardId, cardId, body);
    },
    { ...place, body: paragraph('Seen from elsewhere') },
  );
  await expect(list).toHaveCount(count + 1);
  await expect(list.last()).toContainText('Seen from elsewhere');
  // Not the reader's, but the reader is the board's admin, who deletes
  // anyone's comment (`deleteComment` in the contract).
  await expect(list.last().getByRole('button', { name: /^Delete the comment/ })).toHaveCount(1);
});

test('attachments: several files at once, a link to each, deleting and bringing back', async ({
  page,
}) => {
  const place = await openTaskCard(page);
  const section = page.getByTestId('card-attachments');
  const rows = section.locator('[data-attachment]');
  await expect(rows).toHaveCount(0);

  await page.getByTestId('attach-input').setInputFiles([
    { name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('some notes') },
    { name: 'figures.csv', mimeType: 'text/csv', buffer: Buffer.alloc(3 * 1024, 'x') },
  ]);
  await expect(rows).toHaveCount(2);
  const notes = rows.filter({ hasText: 'notes.txt' });
  await expect(notes).toContainText('10 B');
  await expect(rows.filter({ hasText: 'figures.csv' })).toContainText('3.0 KiB');
  await expect(notes.getByRole('link', { name: 'notes.txt' })).toHaveAttribute(
    'download',
    'notes.txt',
  );
  await expect(notes.getByRole('link')).toHaveAttribute('href', /^blob:/);
  await expect(section.locator('[data-upload]')).toHaveCount(0);

  await notes.getByRole('button', { name: 'Delete notes.txt' }).click();
  await expect(rows).toHaveCount(1);
  await cardMenu(page, 'undo');
  await expect(rows).toHaveCount(2);
  const handle = await dev(page);
  const names = await handle.evaluate(
    async ({ backend }, { boardId, cardId }) =>
      (await backend.attachments(boardId, cardId)).map((each) => each.name),
    place,
  );
  expect([...names].sort()).toEqual(['figures.csv', 'notes.txt']);
});

test('an upload shows how far it is, in place and in the stack, and can be given up; one that fails stays until dismissed', async ({
  page,
}) => {
  await openTaskCard(page);
  // Before the backend is slowed down for the upload: a slow join of the body's room says so in
  // a line of its own, which would push the attachments down under a click.
  await cardStands(page);
  const section = page.getByTestId('card-attachments');
  const uploads = section.locator('[data-upload]');
  const file = (name: string): { name: string; mimeType: string; buffer: Buffer } => ({
    name,
    mimeType: 'text/plain',
    buffer: Buffer.from('x'.repeat(64)),
  });

  // Slow enough to be seen on its way.
  await setLatency(page, 1500);
  await page.getByTestId('attach-input').setInputFiles([file('slow.txt')]);
  const slow = uploads.filter({ hasText: 'slow.txt' });
  const stacked = page.getByTestId('transfers').locator('[data-transfer="upload"]');
  await expect(slow.getByRole('progressbar', { name: 'Uploading slow.txt' })).toBeVisible();
  await expect(stacked.filter({ hasText: 'slow.txt' })).toBeVisible();
  // Given up in place, it is given up in the stack too: the same upload.
  await slow.getByRole('button', { name: 'Cancel the upload of slow.txt' }).click();
  await expect(uploads).toHaveCount(0);
  await expect(stacked).toHaveCount(0);
  await setLatency(page, 40);

  // The next upload is refused as too large.
  const handle = await dev(page);
  await handle.evaluate(async ({ backend }) => {
    const refusal = await backend.card('nowhere', 'nothing').catch((error: unknown) => error);
    const Refusal = (refusal as BackendError).constructor as typeof BackendError;
    backend.failNext('upload', new Refusal(413, { limit: 1024 }));
  });
  await page.getByTestId('attach-input').setInputFiles([file('refused.txt')]);
  const refused = uploads.filter({ hasText: 'refused.txt' });
  await expect(refused).toContainText('Not uploaded');
  await expect(refused).toHaveAttribute('data-failed', '');
  // Why is told where every upload is, and not again where problems are.
  await expect(stacked.filter({ hasText: 'refused.txt' })).toContainText('It is larger than');
  await expect(page.getByTestId('problems').locator('[data-problem]')).toHaveCount(0);
  await refused.getByRole('button', { name: 'Dismiss refused.txt' }).click();
  await expect(uploads).toHaveCount(0);
  await expect(stacked).toHaveCount(0);
  // Given up and refused: neither was attached.
  await expect(section.locator('[data-attachment]')).toHaveCount(0);
});

test('files dropped on the attachments are attached', async ({ page }) => {
  await openTaskCard(page);
  // The place of the button is measured, and dropped on: the body above it is all there.
  await cardStands(page);
  // Expand sub-cards first so a relocated drop zone would move below `card-subcards`.
  await page.getByTestId('card-subcards-add').click();
  await expect(page.getByTestId('card-subcards')).toBeVisible();

  const section = page.getByTestId('card-attachments');
  const attachButton = section.getByTestId('attach');
  const initialBox = await attachButton.boundingBox();
  if (!initialBox) throw new Error('folded attach button missing');

  const dataTransfer = await page.evaluateHandle(() => {
    const transfer = new DataTransfer();
    transfer.items.add(new File(['dropped'], 'dropped.txt', { type: 'text/plain' }));
    transfer.items.add(new File(['too'], 'second.txt', { type: 'text/plain' }));
    return transfer;
  });

  // Real child traversal (`enter root -> enter child -> leave root -> leave child`) stays folded cleanly.
  await section.dispatchEvent('dragenter', { dataTransfer });
  await expect(section).toHaveAttribute('data-over', '');
  await expect(section).toContainText('Drop files here to attach them');
  await attachButton.dispatchEvent('dragenter', { dataTransfer });
  await section.dispatchEvent('dragleave', { dataTransfer });
  await expect(section).toHaveAttribute('data-over', '');
  await attachButton.dispatchEvent('dragleave', { dataTransfer });
  await expect(section).not.toHaveAttribute('data-over');
  await expect(section).not.toContainText('Drop files here');

  // Re-entering keeps the drop target at the exact folded button coordinates so dropping there attaches.
  await attachButton.dispatchEvent('dragenter', { dataTransfer });
  await expect(section).toHaveAttribute('data-over', '');
  const activeBox = await attachButton.boundingBox();
  expect(activeBox).toEqual(initialBox);
  const hitInsideDropZone = await page.evaluate(
    ({ x, y }) => {
      const hit = document.elementFromPoint(x, y);
      return Boolean(hit?.closest('[data-testid="card-attachments"]'));
    },
    { x: initialBox.x + initialBox.width / 2, y: initialBox.y + initialBox.height / 2 },
  );
  expect(hitInsideDropZone).toBe(true);

  await attachButton.dispatchEvent('dragover', { dataTransfer });
  await attachButton.dispatchEvent('drop', { dataTransfer });
  await expect(section).not.toContainText('Drop files here');
  await expect(section.locator('[data-attachment]')).toHaveCount(2);
  await expect(section).toContainText('dropped.txt');
  await expect(section).toContainText('second.txt');
});
