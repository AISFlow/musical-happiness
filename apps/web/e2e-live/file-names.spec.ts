/**
 * The name of a file on the real server, as macOS sends it: decomposed (NFD) Korean,
 * with `:` and `?` that Windows takes in no name. The card's attachments send it composed
 * (NFC, `src/lib/api/upload-name.ts`); the server keeps that, offers the download under
 * the name every system takes in both parameters of its `Content-Disposition`, and the
 * button beside it saves the same bytes again.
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

const sha = (bytes: Buffer): string => createHash('sha256').update(bytes).digest('hex');

const COMPOSED = '한글 보고서: 2026?.pdf';
/** The name it is saved under: as every system takes it. */
const SAVED = '한글 보고서_ 2026_.pdf';
const DISPOSITION =
  'attachment; filename="_ __ 2026_.pdf"; filename*=UTF-8\'\'%ED%95%9C%EA%B8%80%20%EB%B3%B4%EA%B3%A0%EC%84%9C_%202026_.pdf';

test('a name macOS sends decomposed goes up composed and comes down under one name', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('names');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: 'Names',
    cards: [{ title: 'The report', status: 'To do' }],
  });
  const cardId = board.cards['The report'] ?? '';
  const decomposed = COMPOSED.normalize('NFD');
  expect(decomposed).not.toBe(COMPOSED);
  const bytes = Buffer.from('%PDF-1.4\n% a report\n');
  const sent: string[] = [];
  page.on('request', (request) => {
    if (request.method() === 'POST' && request.url().endsWith('/uploads')) {
      const meta = request.headers()['upload-metadata'] ?? '';
      for (const pair of meta.split(',').map((entry) => entry.trim())) {
        const [key, b64] = pair.split(' ');
        if (key === 'filename' && b64) sent.push(Buffer.from(b64, 'base64').toString('utf8'));
      }
    }
  });

  const errors = watchErrors(page);
  await page.goto(boardPath(board, board.viewId, cardId));
  await signInOnPage(page, owner);
  const section = page.getByTestId('card-attachments');
  await expect(section).toBeVisible();
  await page
    .getByTestId('attach-input')
    .setInputFiles({ name: decomposed, mimeType: 'application/pdf', buffer: bytes });
  const row = section.locator('[data-attachment]');
  await expect(row).toHaveCount(1);
  await expect(row).toContainText(COMPOSED);
  expect(sent).toEqual([COMPOSED]);

  const attachments = (await (
    await api.get(
      `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards/${cardId}/attachments`,
    )
  ).json()) as Schemas['Block'][];
  expect(attachments.map((attachment) => attachment.title)).toEqual([COMPOSED]);
  const fileId = String(attachments[0]?.fields.fileId);
  const file = `/api/v1/w/${board.workspaceId}/containers/${board.boardId}/files/${fileId}`;
  const info = (await (await api.get(`${file}/info`)).json()) as Schemas['FileRecord'];
  expect(info.name).toBe(COMPOSED);
  const served = await api.get(file);
  expect(served.headers()['content-disposition']).toBe(DISPOSITION);
  expect(sha(await served.body())).toBe(sha(bytes));

  // The button beside it saves the same bytes, under a name the browser keeps composed.
  const downloading = page.waitForEvent('download');
  await section.getByRole('button', { name: `Download ${COMPOSED}` }).click();
  const download = await downloading;
  // As every system takes it, as the server offers it; WebKit's download writes a space as `_`.
  const saved = download.suggestedFilename();
  expect([SAVED, SAVED.replaceAll(' ', '_')]).toContain(saved);
  const stream = await download.createReadStream();
  const chunks: Buffer[] = [];
  for await (const chunk of stream) chunks.push(chunk as Buffer);
  expect(sha(Buffer.concat(chunks))).toBe(sha(bytes));

  await expect(page.locator('[data-problem]')).toHaveCount(0);
  await api.dispose();
  expect(errors).toEqual([]);
});
