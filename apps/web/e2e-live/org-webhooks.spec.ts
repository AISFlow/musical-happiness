/**
 * The organization's webhooks on the real server: its administrator opens them
 * on the organization screen, registers an endpoint at a receiver of the test's
 * own, is shown its secret once, and sends it a test; then a card is made. The
 * receiver is posted both within seconds, each signed with that secret over
 * `t`, a dot and the body as it came, and naming its event by identifiers
 * alone; the endpoint's log says they were delivered. The endpoint is deleted
 * at the end, and so is one a failed try left, so nothing more is posted to a
 * receiver that is gone. With `FVOCI_SCREENS` set the section is pictured under
 * `target/screens/org/`.
 */
import { createHmac, timingSafeEqual } from 'node:crypto';
import { createServer, type IncomingHttpHeaders, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { screensDir } from '../e2e/screens.ts';
import { sidebar } from '../e2e/shell.support.ts';

import {
  ADMIN,
  invitation,
  makeBoard,
  signedIn,
  signInOnPage,
  uniqueName,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

interface Heard {
  headers: IncomingHttpHeaders;
  raw: Buffer;
}

/** A receiver on a loopback port that answers 204 and keeps what it is posted. */
async function receiver(): Promise<{ url: string; heard: Heard[]; server: Server }> {
  const heard: Heard[] = [];
  const server = createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      heard.push({ headers: request.headers, raw: Buffer.concat(chunks) });
      response.writeHead(204).end();
    });
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.1:${port}/hook`, heard, server };
}

/** Whether `heard` is signed with `secret`, as a receiver checks it. */
function signedWith(heard: Heard, secret: string): boolean {
  const header = String(heard.headers['fvoci-signature'] ?? '');
  const match = /^t=(\d+),v1=([0-9a-f]{64})$/.exec(header);
  if (!match) return false;
  const [, t, v1] = match;
  const expected = createHmac('sha256', secret).update(`${t}.`).update(heard.raw).digest();
  return timingSafeEqual(expected, Buffer.from(v1 ?? '', 'hex'));
}

/** The organization the administrator administers. */
async function administered(api: APIRequestContext): Promise<string> {
  const organizations = (await (await api.get('/api/v1/users/me/organizations')).json()) as {
    id: string;
    role: string;
  }[];
  const orgId = organizations.find((one) => one.role === 'admin')?.id;
  if (!orgId) throw new Error('the administrator administers no organization');
  return orgId;
}

/** Deletes the endpoints of the administrator's organization that post to `url`. */
async function forget(api: APIRequestContext, url: string): Promise<void> {
  const orgId = await administered(api);
  const endpoints = (await (await api.get(`/api/v1/org/${orgId}/webhooks`)).json()) as {
    id: string;
    url: string;
  }[];
  for (const one of endpoints.filter((endpoint) => endpoint.url === url)) {
    await api.delete(`/api/v1/org/${orgId}/webhooks/${one.id}`);
  }
}

/** Closes the receiver and the connections it still holds. */
function close(server: Server): Promise<void> {
  server.closeAllConnections();
  return new Promise((closed) => {
    server.close(() => {
      closed();
    });
  });
}

async function picture(page: Page, name: string): Promise<void> {
  if (!process.env.FVOCI_SCREENS) return;
  await page.screenshot({ path: `${screensDir('org')}/${name}-wide.png`, fullPage: true });
}

test('an administrator registers a webhook and its receiver is posted signed events', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  await invitation(base);
  const { url, heard, server } = await receiver();
  const api = await signedIn(base, ADMIN);
  try {
    const errors = watchErrors(page);
    await page.goto('/');
    await signInOnPage(page, ADMIN);
    await sidebar(page).getByTestId('open-organization').click();
    const screen = page.getByTestId('org-page');
    await screen.getByTestId('org-webhooks-open').click();
    const section = screen.getByTestId('org-webhooks');
    await expect(section.getByRole('heading', { name: 'Webhooks' })).toBeFocused();

    await section.getByTestId('org-webhook-add').click();
    await section.getByTestId('org-webhook-url').fill(url);
    await section.getByTestId('org-webhook-description').fill('Test receiver');
    await section.getByTestId('org-webhook-submit').click();
    const shown = section.getByTestId('org-webhook-secret-value');
    await expect(shown).toHaveValue(/^whsec_[A-Za-z0-9_-]{43}$/);
    await expect(shown).toBeFocused();
    const secret = await shown.inputValue();
    await picture(page, 'webhooks-secret');
    await section.getByRole('button', { name: 'I stored it' }).click();
    await expect(section.getByTestId('org-webhook-secret')).toHaveCount(0);
    await expect(page.locator('body')).not.toContainText(secret);

    const endpoint = section.getByTestId('org-webhook').filter({ hasText: url });
    await expect(endpoint.getByTestId('org-webhook-state')).toHaveText('On');
    await endpoint.getByTestId('org-webhook-test').click();
    await expect(section.getByRole('status')).toHaveText('A test event is on its way.');

    const title = uniqueName('Webhook card');
    const board = await makeBoard(api, { title: uniqueName('Hooks'), cards: [{ title }] });
    const cardId = board.cards[title] ?? '';

    const typeOf = (one: Heard): string =>
      (JSON.parse(one.raw.toString()) as { type: string }).type;
    await expect
      .poll(() => heard.map(typeOf).sort(), { timeout: 20_000 })
      .toEqual(['card.created', 'webhook.test']);
    for (const one of heard) {
      expect(signedWith(one, secret), String(one.headers['fvoci-signature'])).toBe(true);
      const body = JSON.parse(one.raw.toString()) as { id: string; data?: { cardId?: string } };
      expect(one.headers['fvoci-event-id']).toBe(body.id);
      expect(one.raw.toString()).not.toContain(title);
    }
    const card = heard.find((one) => typeOf(one) === 'card.created');
    expect(
      (JSON.parse(card?.raw.toString() ?? '{}') as { data: { cardId: string } }).data.cardId,
    ).toBe(cardId);

    await endpoint.getByTestId('org-webhook-log').click();
    const log = endpoint.getByTestId('org-webhook-delivery');
    await expect(log).toHaveCount(2);
    for (const row of await log.all()) {
      await expect(row).toHaveAttribute('data-state', 'delivered');
      await expect(row).toContainText('HTTP 204');
    }
    await picture(page, 'webhooks-log');

    await endpoint.getByRole('button', { name: 'Delete' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
    await expect(endpoint).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    // A try that failed on the way leaves no endpoint posting to a receiver that is gone.
    try {
      await forget(api, url);
    } finally {
      await close(server);
    }
  }
});

test('selects Slack and Discord payload presets and delivers signed formatted test payloads', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  await invitation(base);
  const { url, heard, server } = await receiver();
  const api = await signedIn(base, ADMIN);
  try {
    const errors = watchErrors(page);
    await page.goto('/');
    await signInOnPage(page, ADMIN);
    await sidebar(page).getByTestId('open-organization').click();
    const screen = page.getByTestId('org-page');
    await screen.getByTestId('org-webhooks-open').click();
    const section = screen.getByTestId('org-webhooks');

    await section.getByTestId('org-webhook-add').click();
    await section.getByTestId('org-webhook-url').fill(url);
    await section.getByTestId('org-webhook-description').fill('Preset receiver');
    await section.getByTestId('org-webhook-format').selectOption('slack');
    await section.getByTestId('org-webhook-submit').click();

    const shown = section.getByTestId('org-webhook-secret-value');
    await expect(shown).toHaveValue(/^whsec_[A-Za-z0-9_-]{43}$/);
    const secret = await shown.inputValue();
    await section.getByRole('button', { name: 'I stored it' }).click();

    const endpoint = section.getByTestId('org-webhook').filter({ hasText: url });
    await expect(endpoint.getByTestId('org-webhook-format-label')).toHaveText('Slack (Block Kit)');
    await endpoint.getByTestId('org-webhook-test').click();

    await expect.poll(() => heard.length, { timeout: 20_000 }).toBeGreaterThanOrEqual(1);
    const slackPost = heard[0];
    if (!slackPost) throw new Error('expected Slack delivery');
    expect(signedWith(slackPost, secret)).toBe(true);
    const slackBody = JSON.parse(slackPost.raw.toString()) as {
      text: string;
      blocks: { type: string }[];
    };
    expect(slackBody.text).toContain('Webhook test');
    expect(slackBody.blocks.map((b) => b.type)).toEqual(['header', 'section', 'context']);

    // Switch preset to Discord via Edit and verify signed Discord Embed delivery.
    await endpoint.getByTestId('org-webhook-edit').click();
    await section.getByTestId('org-webhook-format').selectOption('discord');
    await section.getByTestId('org-webhook-submit').click();
    await expect(endpoint.getByTestId('org-webhook-format-label')).toHaveText('Discord (Embed)');

    const countBefore = heard.length;
    await endpoint.getByTestId('org-webhook-test').click();
    await expect.poll(() => heard.length, { timeout: 20_000 }).toBeGreaterThan(countBefore);
    const discordPost = heard[countBefore];
    if (!discordPost) throw new Error('expected Discord delivery');
    expect(signedWith(discordPost, secret)).toBe(true);
    const discordBody = JSON.parse(discordPost.raw.toString()) as {
      content: string;
      allowed_mentions: { parse: string[] };
      embeds: { title: string; timestamp?: string }[];
    };
    expect(discordBody.allowed_mentions.parse).toEqual([]);
    expect(discordBody.embeds[0]?.title).toBe('fvoci: Webhook test');
    expect(discordBody.embeds[0]?.timestamp).toBeTruthy();

    await endpoint.getByRole('button', { name: 'Delete' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
    await expect(endpoint).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    try {
      await forget(api, url);
    } finally {
      await close(server);
    }
  }
});
