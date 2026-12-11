/**
 * The content security policy the real server sends, with the engines running under
 * it: a formula, a coloured code block, a diagram, a PDF and a Hangul document in the
 * viewer's frame. Nothing is refused, in the page or in a frame; and what a policy
 * does refuse is seen by both ways the tests watch for it, so that "nothing" is not
 * the silence of a watcher that hears nothing. (The maps are in geo-pmtiles-map.)
 */
import { expect, test } from '@playwright/test';

import { koreanHwpx } from '../tests/support/hwp-files.ts';
import { koreanPdf } from '../tests/support/viewer-files.ts';

import { refusals, watchRefusals } from './errors.support.ts';
import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

const text = (value: string): object => ({ type: 'text', text: value });

const BODY = {
  type: 'doc',
  content: [
    { type: 'paragraph', content: [text('The engines:')] },
    { type: 'blockMath', attrs: { latex: '\\int_0^1 x^2\\,dx = \\frac{1}{3}' } },
    {
      type: 'codeBlock',
      attrs: { language: 'python' },
      content: [text('def one():\n    return 1')],
    },
    { type: 'codeBlock', attrs: { language: 'mermaid' }, content: [text('graph TD\n  A --> B')] },
  ],
};

test('the engines run under the policy of the server, and it refuses nothing of theirs', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('policy');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: 'Engines',
    cards: [{ title: 'All of them', status: 'To do' }],
  });
  const cardId = board.cards['All of them'] ?? '';
  const cardAt = `/api/v1/w/${board.workspaceId}/cards/${cardId}`;
  const card: unknown = await (await api.get(cardAt)).json();
  const readAt =
    typeof card === 'object' && card !== null && 'updatedAt' in card ? card.updatedAt : undefined;
  expect(typeof readAt, 'the card says when it was written').toBe('number');
  expect((await api.patch(cardAt, { data: { readAt, body: BODY } })).ok()).toBe(true);

  const errors = watchErrors(page);
  await watchRefusals(page);
  await page.goto(boardPath(board, board.viewId, cardId));
  await signInOnPage(page, owner);
  const body = page.getByTestId('card-body');
  await expect(body).toHaveAttribute('data-editor', 'ready');
  await expect(body.locator('.doc-math .katex').first()).toBeVisible({ timeout: 30_000 });
  await expect(body.locator('.doc-code-keyword').first()).toHaveText('def', { timeout: 30_000 });
  await expect(body.locator('.doc-diagram-block')).toHaveAttribute('data-state', 'drawn', {
    timeout: 30_000,
  });

  await page.getByTestId('attach-input').setInputFiles([
    { name: 'minutes.pdf', mimeType: 'application/pdf', buffer: koreanPdf(2) },
    { name: 'minutes.hwpx', mimeType: 'application/hwp+zip', buffer: koreanHwpx() },
  ]);
  const attached = page.getByTestId('card-attachments');
  await expect(attached.locator('[data-attachment]')).toHaveCount(2);
  const viewer = page.getByTestId('file-viewer');
  const frame = page.frameLocator('[data-testid="file-viewer-frame"]');
  for (const [name, drawn] of [
    ['minutes.pdf', '.textLayer'],
    ['minutes.hwpx', '.hwp-text'],
  ] as const) {
    await attached.getByRole('link', { name, exact: true }).click();
    await expect(viewer).toHaveAttribute('data-status', 'shown');
    await expect(frame.locator(`.page[data-page="1"] ${drawn}`)).not.toBeEmpty();
    // Read while the frame is there: what it kept goes with it.
    expect(await refusals(page)).toEqual([]);
    await viewer.getByRole('button', { name: 'Close' }).click();
    await expect(viewer).toHaveCount(0);
  }

  expect(await refusals(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test('what the policy refuses is seen, on the console and as the event', async ({
  page,
  baseURL,
}) => {
  const owner = person('refused');
  await register(baseURL ?? '', owner);
  const errors = watchErrors(page);
  await watchRefusals(page);
  await page.goto('/');
  await signInOnPage(page, owner);
  expect(await refusals(page)).toEqual([]);

  // A script written into the page, as an injection would: the policy names no such script.
  await page.evaluate(() => {
    const injected = document.createElement('script');
    injected.textContent = 'document.title = "injected"';
    document.head.append(injected);
  });
  // By the address of the frame it happened in: the page's own, wherever the app went.
  await expect
    .poll(() => refusals(page))
    .toEqual([`${new URL(page.url()).pathname}: script-src-elem refused inline`]);
  await expect.poll(() => errors.length).toBe(1);
  expect(errors[0]).toContain('script-src');
  expect(await page.title()).not.toBe('injected');
});
