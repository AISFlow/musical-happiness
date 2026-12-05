/**
 * The webhooks of an organization on its screen (OrgWebhooks.svelte): an answer
 * to an earlier reading of the list never replaces that of a later one, and
 * while a new secret is shown and not yet stored nothing makes another in its
 * place, neither a new endpoint nor a new secret. The focus goes to a new
 * secret, and back to what opened a form that closes; one failure is singular.
 * An endpoint of one workspace is offered no member event, and an address the
 * server refuses says why.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgWebhooks from '$lib/features/organization/webhooks/OrgWebhooks.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type {
  IssuedWebhookEndpoint,
  OrgWebhooks as Api,
  WebhookEndpoint,
} from '$lib/state/org-webhooks.ts';

afterEach(cleanup);

function endpoint(id: string, enabled = true, failures = 0): WebhookEndpoint {
  return {
    id,
    workspaceId: null,
    url: `https://hooks.example.com/${id}`,
    description: '',
    events: ['card.created'],
    enabled,
    disabledReason: enabled ? null : failures > 0 ? 'failing' : 'manual',
    failures,
    createdAt: 0,
    updatedAt: 0,
    secretRotatedAt: 0,
  };
}

function issued(id: string, secret: string): Promise<IssuedWebhookEndpoint> {
  return Promise.resolve({ endpoint: endpoint(id), secret });
}

/** An API of the two endpoints `a` and `b`, with what a test asks in place of its own. */
function api(own: Partial<Api>): Api {
  return {
    list: () => Promise.resolve([endpoint('a'), endpoint('b')]),
    create: () => issued('c', 'whsec_of_c'),
    change: (_orgId, endpointId, patch) =>
      Promise.resolve(endpoint(endpointId, patch.enabled ?? true)),
    remove: () => Promise.resolve(),
    rotateSecret: (_orgId, endpointId) => issued(endpointId, `whsec_new_of_${endpointId}`),
    test: () => Promise.resolve(),
    deliveries: () => Promise.resolve([]),
    redeliver: () => Promise.resolve(),
    ...own,
  };
}

function mount(own: Partial<Api>, workspaces: { id: string; name: string }[] = []): void {
  render(OrgWebhooks, { props: { api: api(own), orgId: 'org', workspaces } });
}

/** The two elements of `found`, which has two. */
function two<T>(found: T[]): [T, T] {
  const [first, second] = found;
  if (first === undefined || second === undefined) throw new Error(`two of ${found.length}`);
  return [first, second];
}

/** Lets every answer given so far, and what it renders, go through. */
function settled(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

describe('the webhooks of the organization', () => {
  it('keeps the list of the latest reading when an earlier one answers last', async () => {
    const answers: ((endpoints: WebhookEndpoint[]) => void)[] = [];
    let first = true;
    const list = vi.fn((): Promise<WebhookEndpoint[]> => {
      if (first) {
        first = false;
        return Promise.resolve([endpoint('a'), endpoint('b')]);
      }
      return new Promise((resolve) => {
        answers.push(resolve);
      });
    });
    mount({ list });
    const [ofA, ofB] = two(await screen.findAllByTestId('org-webhook-toggle'));
    await fireEvent.click(ofA);
    await waitFor(() => {
      expect(answers).toHaveLength(1);
      expect(ofB).toBeEnabled();
    });
    await fireEvent.click(ofB);
    await waitFor(() => {
      expect(answers).toHaveLength(2);
    });
    // The reading after both were turned off answers first; the one between, which
    // still had `b` on, answers last.
    const [between, after] = two(answers);
    after([endpoint('a', false), endpoint('b', false)]);
    between([endpoint('a', false), endpoint('b')]);
    await settled();
    const shown = screen.getAllByTestId('org-webhook').map((row) => row.dataset.enabled);
    expect(shown).toEqual(['false', 'false']);
  });

  it('makes no other secret while one is shown and not yet stored', async () => {
    const rotateSecret = vi.fn((_orgId: string, endpointId: string) =>
      issued(endpointId, `whsec_new_of_${endpointId}`),
    );
    const create = vi.fn(() => issued('c', 'whsec_of_c'));
    mount({ rotateSecret, create });
    await fireEvent.click(await screen.findByTestId('org-webhook-add'));
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://hooks.example.com/c' },
    });
    const [ofA, ofB] = two(screen.getAllByTestId('org-webhook-rotate'));
    await fireEvent.click(ofA);
    const asked = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(within(asked).getByRole('button', { name: 'New secret' }));
    const secret = await screen.findByTestId('org-webhook-secret-value');
    expect(secret).toHaveValue('whsec_new_of_a');
    expect(screen.getByTestId('org-webhooks-secret-pending')).toHaveTextContent(/I stored it/);
    await waitFor(() => {
      expect(screen.queryByTestId('confirm-dialog')).toBeNull();
    });

    // Neither the other endpoint's new secret nor the endpoint being added is made.
    expect(ofB).toBeDisabled();
    const submit = screen.getByTestId('org-webhook-submit');
    expect(submit).toBeDisabled();
    await fireEvent.click(ofB);
    const form = submit.closest('form');
    if (!form) throw new Error('the form of the new endpoint');
    await fireEvent.submit(form);
    await settled();
    expect(screen.queryByTestId('confirm-dialog')).toBeNull();
    expect(rotateSecret).toHaveBeenCalledTimes(1);
    expect(create).not.toHaveBeenCalled();
    expect(screen.getByTestId('org-webhook-secret-value')).toHaveValue('whsec_new_of_a');

    // Once it is said to be stored, the next secret may be made.
    await fireEvent.click(screen.getByRole('button', { name: 'I stored it' }));
    expect(screen.queryByTestId('org-webhooks-secret-pending')).toBeNull();
    expect(ofB).toBeEnabled();
    expect(screen.getByTestId('org-webhook-submit')).toBeEnabled();
  });

  it('puts the focus on a new secret, and back on what opened a form that closes', async () => {
    const change = vi.fn((_orgId: string, endpointId: string) =>
      Promise.resolve(endpoint(endpointId)),
    );
    mount({ change });
    const add = await screen.findByTestId('org-webhook-add');
    await fireEvent.click(add);
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(screen.getByTestId('org-webhook-add')).toHaveFocus();
    });

    const [editA] = two(screen.getAllByTestId('org-webhook-edit'));
    await fireEvent.click(editA);
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(two(screen.getAllByTestId('org-webhook-edit'))[0]).toHaveFocus();
    });
    await fireEvent.click(two(screen.getAllByTestId('org-webhook-edit'))[1]);
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    await waitFor(() => {
      expect(change).toHaveBeenCalledTimes(1);
      expect(two(screen.getAllByTestId('org-webhook-edit'))[1]).toHaveFocus();
    });

    await fireEvent.click(screen.getByTestId('org-webhook-add'));
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://hooks.example.com/c' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    const secret = await screen.findByTestId('org-webhook-secret-value');
    await waitFor(() => {
      expect(secret).toHaveFocus();
    });
    expect(secret).toHaveAccessibleDescription(/Shown only this once/);
  });

  it('puts the focus on a rotated secret once the question closes', async () => {
    mount({});
    const [ofA] = two(await screen.findAllByTestId('org-webhook-rotate'));
    await fireEvent.click(ofA);
    const asked = await screen.findByTestId('confirm-dialog');
    // The question has taken the focus, as it has by the time anybody answers it.
    await waitFor(() => {
      expect(asked.contains(document.activeElement)).toBe(true);
    });
    await fireEvent.click(within(asked).getByRole('button', { name: 'New secret' }));
    const secret = await screen.findByTestId('org-webhook-secret-value');
    await waitFor(() => {
      expect(screen.queryByTestId('confirm-dialog')).toBeNull();
    });
    await settled();
    expect(secret).toHaveFocus();
  });

  it('says one failure in a row in the singular', async () => {
    mount({
      list: () => Promise.resolve([endpoint('a', true, 1), endpoint('b', false, 1)]),
    });
    const [ofA, ofB] = two(await screen.findAllByTestId('org-webhook-state'));
    expect(ofA).toHaveTextContent(/^On · 1 failure$/);
    expect(ofB).toHaveTextContent(/^Turned off after 1 failure$/);
  });

  it('offers an endpoint of one workspace no member event, and says why an address is refused', async () => {
    const create = vi.fn<Api['create']>(() =>
      Promise.reject(new BackendError(400, { detail: 'refused', reason: 'webhook_url_refused' })),
    );
    mount({ create }, [{ id: 'w1', name: 'Design' }]);
    await fireEvent.click(await screen.findByTestId('org-webhook-add'));
    expect(screen.getByTestId('org-webhook-event-member.joined')).toBeInTheDocument();
    await fireEvent.change(screen.getByTestId('org-webhook-scope'), { target: { value: 'w1' } });
    expect(screen.queryByTestId('org-webhook-event-member.joined')).toBeNull();
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://10.0.0.1/in' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    expect(create).toHaveBeenCalledExactlyOnceWith('org', {
      url: 'https://10.0.0.1/in',
      description: '',
      events: ['card.created'],
      workspaceId: 'w1',
    });
    await waitFor(() => {
      expect(screen.getByTestId('org-webhooks-problem')).toHaveTextContent(
        /^That address is not taken/,
      );
    });
  });
});
