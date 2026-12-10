/**
 * A large save the server cannot read just now is kept where it was written and
 * sent again until it can. With two large bodies of the reader's own held open
 * (an account sends two at once), a diary day's first text of more than 64 KiB
 * is refused (429 `large_bodies_busy`): it stays in its editor with nothing
 * told, and is saved once the two are done, as the server and a load show.
 */
import { connect, type Socket } from 'node:net';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { person, register, signedIn, signInOnPage, type Schemas } from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'Asia/Seoul' });

/** Today in Seoul, as the page has it. */
function todayInSeoul(): string {
  return new Intl.DateTimeFormat('en-CA', {
    timeZone: 'Asia/Seoul',
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  }).format(new Date());
}

const editorOf = (page: Page, date: string) =>
  page
    .locator(`[data-testid="diary-year"][data-date="${date}"]`)
    .locator('[contenteditable="true"]')
    .first();

interface Node {
  text?: string;
  content?: Node[];
}

const textOf = (node: Node | null | undefined): string =>
  node ? (node.text ?? '') + (node.content ?? []).map(textOf).join('') : '';

/** The reader's own space, and their first diary in it. */
async function aDiary(api: APIRequestContext): Promise<{ ownId: string; diaryId: string }> {
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const own = workspaces.find((workspace) => workspace.kind === 'personal');
  if (!own) throw new Error('no own space');
  const made = await api.post(`/api/v1/w/${own.id}/diaries`, { data: { ifNone: true } });
  expect(made.ok()).toBe(true);
  return { ownId: own.id, diaryId: ((await made.json()) as Schemas['Container']).id };
}

/** The text of the entry of `date`, as the server holds it. */
async function storedOn(api: APIRequestContext, ownId: string, diaryId: string, date: string) {
  const answer = await api.get(`/api/v1/w/${ownId}/diaries/${diaryId}/days/${date.slice(5)}`);
  expect(answer.ok()).toBe(true);
  const entries = (await answer.json()) as Schemas['DiaryEntry'][];
  return textOf(entries.find((entry) => entry.date === date)?.body);
}

/**
 * A request with the cookies `cookie` that holds one of its account's permits: a
 * JSON body of 12 MiB, more than 64 KiB of it sent at once and then 160 KiB a
 * second, well over the floor, until the socket is destroyed.
 */
async function holding(base: string, cookie: string, path: string): Promise<Socket> {
  const address = new URL(base);
  const socket = connect(Number(address.port), address.hostname);
  await new Promise<void>((resolve, reject) => {
    socket.once('connect', resolve);
    socket.once('error', reject);
  });
  socket.on('error', () => undefined);
  socket.write(
    `POST ${path} HTTP/1.1\r\nHost: ${address.host}\r\nCookie: ${cookie}\r\n` +
      'X-Requested-With: XMLHttpRequest\r\nContent-Type: application/json\r\n' +
      `Content-Length: ${String(12 * 1024 * 1024)}\r\n\r\n`,
  );
  socket.write(' '.repeat(65 * 1024 + 1));
  const feeding = setInterval(() => socket.write(' '.repeat(16 * 1024)), 100);
  socket.once('close', () => {
    clearInterval(feeding);
  });
  return socket;
}

test('a diary day’s first text past 64 KiB waits for room, kept, and is saved', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const who = person('large-save');
  await register(base, who);
  const api = await signedIn(base, who);
  const { ownId, diaryId } = await aDiary(api);
  const today = todayInSeoul();
  await page.goto(`/w/${ownId}/diaries/${diaryId}`);
  await signInOnPage(page, who);
  await expect(page.getByTestId('diary-page')).toBeVisible();

  const cookie = (await page.context().cookies())
    .map((each) => `${each.name}=${each.value}`)
    .join('; ');
  const boards = `/api/v1/w/${ownId}/boards`;
  const held = [await holding(base, cookie, boards), await holding(base, cookie, boards)];
  // The two hold the account's permits once the server has read past 64 KiB of each.
  const large = JSON.stringify({ title: 'padded', pad: 'x'.repeat(70 * 1024) });
  await expect
    .poll(async () => (await api.post(boards, { data: large })).status(), { timeout: 10_000 })
    .toBe(429);

  const text = Array.from({ length: 6500 }, (_, at) => `Line ${String(at)} of a long day.`).join(
    ' ',
  );
  const refused = page.waitForResponse(
    (answer) => answer.status() === 429 && answer.url().includes(`/diaries/${diaryId}/entries/`),
  );
  await editorOf(page, today).click();
  await page.keyboard.insertText(text);
  expect(((await (await refused).json()) as { reason?: string }).reason).toBe('large_bodies_busy');
  await expect(editorOf(page, today)).toContainText('Line 6499 of a long day.');
  await expect(page.getByTestId('problems')).not.toContainText('Not saved');

  for (const socket of held) socket.destroy();
  await expect.poll(() => storedOn(api, ownId, diaryId, today), { timeout: 120_000 }).toBe(text);
  await expect(page.getByTestId('problems')).not.toContainText('Not saved');
  await page.reload();
  await expect(editorOf(page, today)).toContainText('Line 6499 of a long day.');
});
