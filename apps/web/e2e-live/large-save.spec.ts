/**
 * A large save the server cannot read just now is kept where it was written and
 * sent again until it can. With two large bodies of the reader's own held open
 * (an account sends two at once), a card's text value of about 100 KiB (in
 * Hangul, within a card's 64,000 characters) is refused (429
 * `large_bodies_busy`), and refused again as it is sent again while they are
 * held: it stays in its field, marked not saved yet on the card, with nothing
 * told, and is stored once the two are done, as the server and a load show. It
 * is sent again as the account it was written by (`X-Fvoci-Account`).
 *
 * A card's values are the web's one write over HTTP whose body passes 64 KiB as
 * people use it; the bodies of cards, pages and diary days go through their
 * editing rooms over the WebSocket.
 */
import { connect, type Socket } from 'node:net';

import { expect, test, type Page } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
} from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

function property(page: Page, name: string) {
  return page
    .getByTestId('card-dialog')
    .locator('[data-property]')
    .filter({ has: page.locator('dt', { hasText: new RegExp(`^\\s*${name}\\s*$`) }) });
}

/**
 * A request with the cookies `cookie` that holds one of its account's permits: a
 * JSON body of 12 MiB, more than 64 KiB of it sent at once and then 120 KiB a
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
  const feeding = setInterval(() => socket.write(' '.repeat(12 * 1024)), 100);
  socket.once('close', () => {
    clearInterval(feeding);
  });
  return socket;
}

test('a card’s value past 64 KiB waits for room, kept as written, and is stored', async ({
  page,
  baseURL,
}) => {
  test.setTimeout(240_000);
  const base = baseURL ?? '';
  const who = person('large-save');
  await register(base, who);
  const api = await signedIn(base, who);
  const board = await makeBoard(api, { title: 'Long notes', cards: [{ title: 'Field notes' }] });
  const cardId = board.cards['Field notes'] ?? '';
  const note = async (): Promise<unknown> =>
    (
      (await (
        await api.get(`/api/v1/w/${board.workspaceId}/cards/${cardId}`)
      ).json()) as Schemas['Card']
    ).properties.note;
  await page.goto(boardPath(board, board.viewId, cardId));
  await signInOnPage(page, who);
  await expect(page.getByTestId('card-dialog')).toBeVisible();

  let sent = 0;
  const accounts: (string | undefined)[] = [];
  page.on('request', (request) => {
    if (request.method() !== 'PATCH' || !request.url().endsWith(`/cards/${cardId}`)) return;
    sent += 1;
    accounts.push(request.headers()['x-fvoci-account']);
  });
  const cookie = (await page.context().cookies())
    .map((each) => `${each.name}=${each.value}`)
    .join('; ');
  const boards = `/api/v1/w/${board.workspaceId}/boards`;
  const held = [await holding(base, cookie, boards), await holding(base, cookie, boards)];
  try {
    // The two hold the account's permits once the server has read past 64 KiB of each.
    // An array, which no route takes as a board: read, it makes nothing.
    const large = JSON.stringify(['x'.repeat(70 * 1024)]);
    await expect
      .poll(async () => (await api.post(boards, { data: large })).status(), { timeout: 10_000 })
      .toBe(429);

    // Hangul: a card's values are at most 64,000 characters, and these pass 100 KiB in UTF-8.
    const text = Array.from(
      { length: 2600 },
      (_, at) => `${String(at)}번째 줄의 현장 메모입니다.`,
    ).join(' ');
    expect(text.length).toBeLessThan(60_000);
    expect(new TextEncoder().encode(text).length).toBeGreaterThan(100 * 1024);
    const refused = page.waitForResponse(
      (answer) =>
        answer.request().method() === 'PATCH' &&
        answer.url().endsWith(`/cards/${cardId}`) &&
        answer.status() === 429,
    );
    await property(page, 'Note').locator('input').fill(text);
    await page.keyboard.press('Enter');
    const answer = await refused;
    expect(((await answer.json()) as { reason?: string }).reason).toBe('large_bodies_busy');
    // Sent again, and refused again, while the two are held: still as written, marked, nothing
    // told.
    await expect.poll(() => sent, { timeout: 30_000 }).toBeGreaterThanOrEqual(3);
    await expect(property(page, 'Note').locator('input')).toHaveValue(text);
    await expect(page.getByTestId('kept-mark')).toBeVisible();
    await expect(page.locator('[data-problem]')).toHaveCount(0);
    expect(await note()).toBeUndefined();

    for (const socket of held) socket.destroy();
    await expect.poll(note, { timeout: 120_000 }).toBe(text);
    await expect(property(page, 'Note').locator('input')).toHaveValue(text);
    await expect(page.getByTestId('kept-mark')).toHaveCount(0);
    await expect(page.locator('[data-problem]')).toHaveCount(0);
    // The first send names no account; each sent again names the one it was written by.
    const me = ((await (await api.get('/api/v1/users/me')).json()) as Schemas['Me']).id;
    expect([accounts[0], new Set(accounts.slice(1))]).toEqual([undefined, new Set([me])]);
    await page.reload();
    await expect(page.getByTestId('card-dialog')).toBeVisible();
    await expect(property(page, 'Note').locator('input')).toHaveValue(
      /2599번째 줄의 현장 메모입니다\.$/u,
    );
  } finally {
    for (const socket of held) socket.destroy();
    // The workspace is every live test's: nothing of this one stays in it.
    await api.delete(`/api/v1/w/${board.workspaceId}/containers/${board.boardId}`);
    await api.delete(`/api/v1/w/${board.workspaceId}/trash/containers/${board.boardId}`);
  }
});
