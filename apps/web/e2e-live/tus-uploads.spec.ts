/**
 * TUS v1.0.0 resumable uploads on the real server:
 * 1. A 22 MiB file goes up in fixed 10 MiB PATCH slices (10 + 10 + 2 MiB); a simulated
 *    network reset on slice 2 recovers through `HEAD` `Upload-Offset`, resumes cleanly,
 *    and downloads back with the exact SHA-256 digest.
 * 2. Cancelling an in-flight 11 MiB upload terminates the session with `DELETE`, frees
 *    it on the server (`HEAD` answers 404), and leaves no attachment on the card.
 */
import { createHash } from 'node:crypto';

import { expect, test } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

const SLICE_BYTES = 10 * 1024 * 1024;
const sha = (bytes: Buffer): string => createHash('sha256').update(bytes).digest('hex');

function patternBuffer(size: number): Buffer {
  const buf = Buffer.alloc(size);
  for (let i = 0; i < size; i += 1) buf[i] = (i * 29 + (i >> 12)) % 251;
  return buf;
}

test('resumes a 22 MiB TUS upload via HEAD after a simulated disconnect on slice 2', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('tus-resume');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: 'TUS Resume',
    cards: [{ title: 'Big asset', status: 'To do' }],
  });
  const cardId = board.cards['Big asset'] ?? '';
  const bytes = patternBuffer(22 * 1024 * 1024);

  let droppedOnce = false;
  const patchOffsets: string[] = [];
  const headOffsets: string[] = [];

  page.on('response', (response) => {
    if (
      response.request().method() === 'HEAD' &&
      /\/api\/v1\/w\/[^/]+\/uploads\/[^/]+$/.test(response.url())
    ) {
      headOffsets.push(response.headers()['upload-offset'] ?? '');
    }
  });

  await page.route(/\/api\/v1\/w\/[^/]+\/uploads\/[^/]+$/, async (route) => {
    const request = route.request();
    if (request.method() === 'PATCH') {
      const offset = request.headers()['upload-offset'] ?? '';
      patchOffsets.push(offset);
      if (offset === String(SLICE_BYTES) && !droppedOnce) {
        droppedOnce = true;
        await route.abort('connectionreset');
        return;
      }
    }
    await route.continue();
  });

  const errors = watchErrors(page);
  await page.goto(boardPath(board, board.viewId, cardId));
  await signInOnPage(page, owner);
  const section = page.getByTestId('card-attachments');
  await expect(section).toBeVisible();

  await page.getByTestId('attach-input').setInputFiles({
    name: 'archive-22m.bin',
    mimeType: 'application/octet-stream',
    buffer: bytes,
  });

  const told = page
    .getByTestId('transfers')
    .locator('[data-transfer="upload"][data-name="archive-22m.bin"]');
  await expect(told).toHaveAttribute('data-finished', '', { timeout: 30_000 });
  await expect(told).toContainText('archive-22m.bin is uploaded.');

  expect(droppedOnce).toBe(true);
  expect(headOffsets).toContain(String(SLICE_BYTES));
  expect(patchOffsets).toEqual([
    '0',
    String(SLICE_BYTES),
    String(SLICE_BYTES),
    String(SLICE_BYTES * 2),
  ]);

  const attachments = (await (
    await api.get(
      `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards/${cardId}/attachments`,
    )
  ).json()) as Schemas['Block'][];
  expect(attachments).toHaveLength(1);
  expect(attachments[0]).toMatchObject({
    title: 'archive-22m.bin',
    fields: { size: bytes.length },
  });

  const fileId = String(attachments[0]?.fields.fileId);
  const downloaded = await api.get(
    `/api/v1/w/${board.workspaceId}/containers/${board.boardId}/files/${fileId}`,
  );
  expect(downloaded.status()).toBe(200);
  expect(sha(await downloaded.body())).toBe(sha(bytes));

  await expect(page.locator('[data-problem]')).toHaveCount(0);
  await api.dispose();
  expect(errors).toEqual([]);
});

test('cancelling an in-flight TUS upload sends DELETE termination and removes the session', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('tus-cancel');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: 'TUS Cancel',
    cards: [{ title: 'Abortable', status: 'To do' }],
  });
  const cardId = board.cards.Abortable ?? '';
  const bytes = patternBuffer(11 * 1024 * 1024);

  let uploadUrl = '';
  let releaseSecondSlice = (): void => undefined;
  const secondSliceReleased = new Promise<void>((resolve) => {
    releaseSecondSlice = resolve;
  });
  let secondSliceHit = (): void => undefined;
  const secondSliceArrived = new Promise<void>((resolve) => {
    secondSliceHit = resolve;
  });
  const deleteStatuses: number[] = [];

  page.on('response', (response) => {
    if (
      response.request().method() === 'DELETE' &&
      /\/api\/v1\/w\/[^/]+\/uploads\/[^/]+$/.test(response.url())
    ) {
      deleteStatuses.push(response.status());
    }
  });

  await page.route(/\/api\/v1\/w\/[^/]+\/uploads\/[^/]+$/, async (route) => {
    const request = route.request();
    if (
      request.method() === 'PATCH' &&
      request.headers()['upload-offset'] === String(SLICE_BYTES)
    ) {
      uploadUrl = request.url();
      secondSliceHit();
      await secondSliceReleased;
      await route.abort('aborted');
      return;
    }
    await route.continue();
  });

  const errors = watchErrors(page);
  await page.goto(boardPath(board, board.viewId, cardId));
  await signInOnPage(page, owner);
  const section = page.getByTestId('card-attachments');
  await expect(section).toBeVisible();

  await page.getByTestId('attach-input').setInputFiles({
    name: 'cancel-me.bin',
    mimeType: 'application/octet-stream',
    buffer: bytes,
  });

  await secondSliceArrived;
  await section.getByRole('button', { name: 'Cancel the upload of cancel-me.bin' }).click();
  releaseSecondSlice();

  await expect.poll(() => deleteStatuses).toEqual([204]);
  expect(uploadUrl).not.toBe('');
  const afterHead = await api.head(uploadUrl, { headers: { 'Tus-Resumable': '1.0.0' } });
  expect(afterHead.status()).toBe(404);

  const attachments = (await (
    await api.get(
      `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards/${cardId}/attachments`,
    )
  ).json()) as Schemas['Block'][];
  expect(attachments).toEqual([]);
  await api.dispose();
  expect(errors).toEqual([]);
});
