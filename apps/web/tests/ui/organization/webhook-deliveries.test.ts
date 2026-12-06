/**
 * The log of a webhook endpoint (WebhookDeliveries.svelte), a page at a time:
 * "Older" is off on a page that is not full, a page past the first that holds
 * nothing says the log ends there, and a page read late is not shown. A
 * delivery asked for again past the organization's 100, or a test while another is
 * still owed, says why it is not. The
 * memory backend pages the log as the server does.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import WebhookDeliveries from '$lib/features/organization/webhooks/WebhookDeliveries.svelte';
import { BackendError } from '$lib/state/backend.ts';
import { MEMORY_DELIVERIES_PER_PAGE, MemoryOrgWebhooks } from '$lib/state/memory/org-webhooks.ts';
import { World } from '$lib/state/memory/world.ts';
import { DELIVERIES_PER_PAGE, type WebhookDelivery } from '$lib/state/org-webhooks.ts';

afterEach(cleanup);

function delivery(at: number, attempts = 1): WebhookDelivery {
  return {
    eventId: `event-${String(at)}`,
    type: 'card.created',
    createdAt: at,
    state: 'delivered',
    attempts,
    nextAttemptAt: null,
    lastAttemptAt: at,
    lastStatus: 204,
    lastLatencyMs: 5,
    lastError: null,
    deliveredAt: at,
  };
}

/** The deliveries `from` to `to` (not included), the newest first. */
function deliveries(from: number, to: number): WebhookDelivery[] {
  return Array.from({ length: to - from }, (_, at) => delivery(1000 - from - at));
}

function mount(read: (page: number) => Promise<WebhookDelivery[]>, redeliver = vi.fn()): void {
  render(WebhookDeliveries, { props: { read, redeliver } });
}

const older = (): HTMLElement => screen.getByTestId('org-webhook-deliveries-older');
const newer = (): HTMLElement => screen.getByTestId('org-webhook-deliveries-newer');

describe('the log of a webhook endpoint', () => {
  it('reads a page at a time, and Older is off on a page that is not full', async () => {
    const read = vi.fn((page: number) =>
      Promise.resolve(page === 0 ? deliveries(0, DELIVERIES_PER_PAGE) : deliveries(20, 25)),
    );
    mount(read);
    expect(await screen.findAllByTestId('org-webhook-delivery')).toHaveLength(DELIVERIES_PER_PAGE);
    expect(newer()).toBeDisabled();
    await fireEvent.click(older());
    await waitFor(() => {
      expect(screen.getAllByTestId('org-webhook-delivery')).toHaveLength(5);
    });
    expect(read).toHaveBeenLastCalledWith(1);
    expect(older()).toBeDisabled();
    expect(newer()).toBeEnabled();
  });

  it('tries again the page that failed, not the one shown', async () => {
    let olderTries = 0;
    const read = vi.fn((page: number) => {
      if (page === 0) return Promise.resolve(deliveries(0, DELIVERIES_PER_PAGE));
      olderTries += 1;
      if (olderTries === 1) return Promise.reject(new Error('transient'));
      return Promise.resolve(deliveries(20, 25));
    });
    mount(read);
    await screen.findAllByTestId('org-webhook-delivery');
    await fireEvent.click(older());
    await fireEvent.click(await screen.findByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(screen.getAllByTestId('org-webhook-delivery')).toHaveLength(5);
    });
    expect(read).toHaveBeenLastCalledWith(1);
  });

  it('says the log ends on an Older page that holds nothing', async () => {
    mount((page) => Promise.resolve(page === 0 ? deliveries(0, DELIVERIES_PER_PAGE) : []));
    await screen.findAllByTestId('org-webhook-delivery');
    await fireEvent.click(older());
    expect(await screen.findByTestId('org-webhook-deliveries-end')).toHaveTextContent(
      'No older deliveries.',
    );
    expect(screen.queryAllByTestId('org-webhook-delivery')).toHaveLength(0);
    expect(older()).toBeDisabled();
    expect(newer()).toBeEnabled();
  });

  it('shows no page read late, after the reader asked for another', async () => {
    let answerOlder: (page: WebhookDelivery[]) => void = () => undefined;
    const read = vi.fn((page: number) =>
      page === 0
        ? Promise.resolve(deliveries(0, DELIVERIES_PER_PAGE))
        : new Promise<WebhookDelivery[]>((resolve) => {
            answerOlder = resolve;
          }),
    );
    mount(
      read,
      vi.fn(() => Promise.resolve()),
    );
    const [first] = await screen.findAllByTestId('org-webhook-redeliver');
    await fireEvent.click(older());
    // Delivered again while the older page is read: the first page is read again.
    if (!first) throw new Error('a delivery');
    await fireEvent.click(first);
    await waitFor(() => {
      expect(read).toHaveBeenCalledTimes(3);
    });
    answerOlder(deliveries(20, 25));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.getAllByTestId('org-webhook-delivery')).toHaveLength(DELIVERIES_PER_PAGE);
    expect(newer()).toBeDisabled();
  });

  it('says why a delivery is not asked for again past the 100 of its organization', async () => {
    const refused = new BackendError(429, { reason: 'webhook_redeliveries_pending' });
    mount(
      () => Promise.resolve([delivery(1)]),
      vi.fn(() => Promise.reject(refused)),
    );
    await fireEvent.click(await screen.findByTestId('org-webhook-redeliver'));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The organization already has 100 deliveries waiting to be sent again.',
    );
  });

  it('says why a test is not asked for again while another is still owed', async () => {
    const refused = new BackendError(409, { reason: 'webhook_test_pending' });
    mount(
      () => Promise.resolve([delivery(1)]),
      vi.fn(() => Promise.reject(refused)),
    );
    await fireEvent.click(await screen.findByTestId('org-webhook-redeliver'));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Another test of this endpoint is still waiting to be sent.',
    );
  });

  it('says one attempt in the singular', async () => {
    mount(() => Promise.resolve([delivery(2, 1), delivery(1, 3)]));
    const [once, thrice] = await screen.findAllByTestId('org-webhook-delivery');
    expect(once).toHaveTextContent(/1 attempt ·/);
    expect(thrice).toHaveTextContent(/3 attempts ·/);
  });

  it('is paged in memory as the server pages it', async () => {
    expect(MEMORY_DELIVERIES_PER_PAGE).toBe(DELIVERIES_PER_PAGE);
    const webhooks = new MemoryOrgWebhooks(new World(() => 1000));
    const made = await webhooks.create('org', {
      url: 'https://hooks.example.com/in',
      description: '',
      events: ['card.created'],
    });
    for (let at = 0; at < DELIVERIES_PER_PAGE + 5; at += 1) {
      await webhooks.test('org', made.endpoint.id);
    }
    const pages = await Promise.all(
      [0, 1].map((page) => webhooks.deliveries('org', made.endpoint.id, page)),
    );
    expect(pages.map((page) => page.length)).toEqual([DELIVERIES_PER_PAGE, 5]);
  });
});
